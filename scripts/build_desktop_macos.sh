#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# One-command local macOS Tauri desktop packager for Workdeck (.app + .dmg).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
DESKTOP_DIR="${REPO_ROOT}/desktop-tauri"
TAURI_DIR="${DESKTOP_DIR}/src-tauri"
BINARIES_DIR="${TAURI_DIR}/binaries"
RELEASE_CONF="${TAURI_DIR}/tauri.release.conf.json"

ALLOW_DIRTY=0
TARGET_TRIPLE=""

usage() {
  cat <<'EOF'
Usage: scripts/build_desktop_macos.sh [OPTIONS]

Build and bundle Workdeck Desktop (.app and .dmg) on macOS with the bundled
workdeck-server sidecar.

Options:
  --allow-dirty      Allow building with uncommitted git changes in the working tree
  --target <triple>  Override Rust target triple (default: host rustc target)
  -h, --help         Show this help message and exit
EOF
}

die() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --allow-dirty)
      ALLOW_DIRTY=1
      shift
      ;;
    --target)
      [[ $# -ge 2 ]] || die "--target requires a Rust target triple argument"
      TARGET_TRIPLE="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      die "unknown argument: $1"
      ;;
  esac
done

# 1. Verify macOS host and required toolchain prerequisites.
if [[ "$(uname -s)" != "Darwin" ]]; then
  die "this script only runs on macOS (detected $(uname -s))"
fi

for cmd in git cargo rustup rustc shasum; do
  command -v "$cmd" >/dev/null 2>&1 || die "missing required prerequisite: $cmd"
done

TAURI_CMD=()
if cargo tauri --version >/dev/null 2>&1; then
  TAURI_CMD=(cargo tauri)
elif command -v tauri >/dev/null 2>&1; then
  TAURI_CMD=(tauri)
else
  die "Tauri CLI not found. Install it with: cargo install tauri-cli --version '^2' --locked"
fi

# 2. Enforce clean git working tree unless --allow-dirty is explicitly passed.
if [[ "${ALLOW_DIRTY}" -ne 1 ]]; then
  if [[ -n "$(git -C "${REPO_ROOT}" status --porcelain)" ]]; then
    die "git working tree has uncommitted changes; commit/stash first or pass --allow-dirty"
  fi
fi

# 3. Resolve and verify target triple.
if [[ -z "${TARGET_TRIPLE}" ]]; then
  TARGET_TRIPLE="$(rustc -vV | sed -n 's/^host: //p' | head -n 1)"
fi
[[ -n "${TARGET_TRIPLE}" ]] || die "failed to determine Rust host target triple"

if ! rustup target list --installed | grep -Fx -- "${TARGET_TRIPLE}" >/dev/null 2>&1; then
  die "Rust target '${TARGET_TRIPLE}' is not installed; run: rustup target add ${TARGET_TRIPLE}"
fi

echo "==> Workdeck macOS Desktop Build"
echo "    Repository:    ${REPO_ROOT}"
echo "    Target triple: ${TARGET_TRIPLE}"
echo "    Tauri CLI:     $( "${TAURI_CMD[@]}" --version )"

# 4. Build workdeck-server release binary.
echo "==> Building workdeck-server (release, --locked)..."
cargo build \
  --manifest-path "${REPO_ROOT}/Cargo.toml" \
  --release \
  --locked \
  -p workdeck-server \
  --target "${TARGET_TRIPLE}"

CARGO_TARGET_ROOT="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
SERVER_BIN="${CARGO_TARGET_ROOT}/${TARGET_TRIPLE}/release/workdeck-server"
[[ -x "${SERVER_BIN}" ]] || die "expected release binary not found at ${SERVER_BIN}"

# 5. Stage sidecar binary with target triple name required by Tauri externalBin.
mkdir -p "${BINARIES_DIR}"
SIDECAR_DEST="${BINARIES_DIR}/workdeck-server-${TARGET_TRIPLE}"
cp -f "${SERVER_BIN}" "${SIDECAR_DEST}"
chmod 0755 "${SIDECAR_DEST}"
echo "==> Staged sidecar: ${SIDECAR_DEST}"

# 6. Build Tauri .app and .dmg bundles.
echo "==> Running Tauri build (--bundles app,dmg, --locked)..."
(
  cd "${DESKTOP_DIR}"
  "${TAURI_CMD[@]}" build \
    --config "${RELEASE_CONF}" \
    --target "${TARGET_TRIPLE}" \
    --bundles app,dmg \
    -- --locked
)

# 7. Locate built .app and .dmg artifacts and compute SHA-256 digests.
BUNDLE_BASE="${TAURI_DIR}/target/${TARGET_TRIPLE}/release/bundle"
if [[ ! -d "${BUNDLE_BASE}" && -n "${CARGO_TARGET_DIR:-}" ]]; then
  BUNDLE_BASE="${CARGO_TARGET_DIR}/${TARGET_TRIPLE}/release/bundle"
fi

APP_PATH=""
if [[ -d "${BUNDLE_BASE}/macos" ]]; then
  APP_PATH="$(find "${BUNDLE_BASE}/macos" -maxdepth 1 -name '*.app' -print | head -n 1 || true)"
fi

DMG_PATH=""
if [[ -d "${BUNDLE_BASE}/dmg" ]]; then
  DMG_PATH="$(find "${BUNDLE_BASE}/dmg" -maxdepth 1 -name '*.dmg' -print | head -n 1 || true)"
fi

echo ""
echo "========================================================================"
echo "Workdeck macOS Desktop Build Complete"
echo "========================================================================"
if [[ -n "${APP_PATH}" ]]; then
  echo "App bundle: ${APP_PATH}"
  if [[ -f "${APP_PATH}/Contents/MacOS/Workdeck" ]]; then
    shasum -a 256 "${APP_PATH}/Contents/MacOS/Workdeck"
  fi
else
  echo "App bundle: (not found under ${BUNDLE_BASE}/macos)"
fi

if [[ -n "${DMG_PATH}" && -f "${DMG_PATH}" ]]; then
  echo "DMG image:  ${DMG_PATH}"
  shasum -a 256 "${DMG_PATH}"
else
  echo "DMG image:  (not found under ${BUNDLE_BASE}/dmg)"
fi

echo ""
echo "NOTICE (Unsigned / Ad-Hoc Local Build):"
echo "  Unless APPLE_SIGNING_IDENTITY and Apple Developer ID notarization"
echo "  credentials were configured, this local bundle is unsigned or ad-hoc"
echo "  signed and is NOT Apple-notarized. macOS Gatekeeper may block or"
echo "  quarantine un-notarized builds downloaded from another machine."
echo "  For local testing only, verify checksums above or sign & notarize"
echo "  with 'codesign' + 'xcrun notarytool' before distributing."
echo "========================================================================"
