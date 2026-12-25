# Workdeck Native Desktop Application (Tauri 2)

Clean-room, open-source (**`MIT OR Apache-2.0`**) **Tauri 2** native desktop client (**`v1.0.0` GA**) for macOS, Windows, and Linux.

## What's Inside

- **[`launcher/`](./launcher/)**: Zero-build bilingual (`中文 / English`) desktop launcher (`index.html`, `styles.css`, `app.js`) with adaptive `light-dark()` theming, native `<dialog>` confirmation, expandable `<details>` diagnostic panels, zero `innerHTML`/`eval`/CDN scripts, and three primary launch modes:
  1. **Built-In Local Team Server (Persistent)** — spawns the bundled `workdeck-server` sidecar on an ephemeral `127.0.0.1:<port>` backed by crash-safe storage in the OS application data directory (`app_data_dir()/workspace-data`), waits for `/api/health`, and navigates straight into Workdeck.
  2. **Instant Local Demo (`--demo`)** — starts an ephemeral sandbox preloaded with all 8 modules and a simulated Android conference panel (`panel-room-301`).
  3. **Connect to Self-Hosted Team Server (`https://...`)** — validates URLs, tests live TCP reachability, manages persistent server profiles (`profiles.json`), and connects with one click.
  - Plus on-demand **Desktop Security & Diagnostics** panels surfacing:
    - **`v1.0.0 GA`** version badge and **Attended Remote Assistance (Telepane)** platform capability badge.
    - **Verify Signed Release Manifest (Weir Ed25519)** expandable verifier drawer.
    - **Attended Remote Assistance (Telepane)** capability summary & one-use invitation validator.
- **[`src-tauri/`](./src-tauri/)**: Standalone Tauri 2 Rust crate (`workdeck-desktop v1.0.0`, `unsafe_code = "forbid"`, `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"`, `clippy::panic = "deny"`) featuring:
  - **[`src/lib.rs`](./src-tauri/src/lib.rs)**: Native System Tray (`Open Workdeck`, `Switch Server / Launcher`, `Quit Workdeck`), sidecar lifecycle management, strict URL validation, and Tauri IPC commands.
  - **[`src/updater.rs`](./src-tauri/src/updater.rs)**: Cryptographic Ed25519 signed release manifest verifier powered by `weir-manifest 1.0.0` (`verify_release_manifest` IPC command). Enforces strict `weir-release-manifest-v2` signatures, weak key rejection, freshness windows, release channel pinning, monotonic SemVer anti-downgrade, and target OS/architecture artifact SHA-256 metadata.
  - **[`src/remote_assist.rs`](./src-tauri/src/remote_assist.rs)**: Attended Remote Assistance capability reporting and one-use invitation validation powered by `telepane-desktop 1.0.0` on macOS/Windows with a compile-safe Linux stub (`get_remote_assist_capabilities` and `validate_remote_assist_invite` IPC commands). Enforces `tp1/<ipv4>:<port>/<base64url-32-byte-key>` syntax, unprivileged ports (`>= 1024`), private LAN or explicit `100.64.0.0/10` CGNAT overlay allowlists, interactive consent, and zero secret-key logging/echoing.
  - **[`src/lan_drop.rs`](./src-tauri/src/lan_drop.rs)**: Native LocalSend v2 compatible LAN Drop streaming receiver powered by `ferry-lan 1.0.0` and `ferry-proto 1.0.0`.
- **[`src-tauri/tauri.conf.json`](./src-tauri/tauri.conf.json)**: Authoritative dev/CI Tauri 2 configuration (`version: "1.0.0"`).
- **[`src-tauri/tauri.release.conf.json`](./src-tauri/tauri.release.conf.json)**: Release overlay (`version: "1.0.0"`) adding `bundle.externalBin = ["binaries/workdeck-server"]` for sidecar installer builds.

## Security Architecture & Trust Boundary

1. **Scoped Tauri IPC**: [`src-tauri/capabilities/default.json`](./src-tauri/capabilities/default.json) grants `core:default` exclusively to the bundled local launcher origin on the `main` window (no remote capability grants). Once the window navigates to a local or remote Workdeck server URL, that server page does not receive desktop IPC privileges.
2. **URL Allowlist**: `validate_server_url()` permits only `https://` URLs or strict loopback `http://` (`127.0.0.1`, `localhost`, `[::1]`) and rejects `javascript:`, `file:`, `data:`, embedded URL credentials, and non-loopback cleartext `http://`.
3. **Cryptographic Update Verification (`weir-manifest`)**: Release manifests are strictly verified against pinned Ed25519 verifying keys with channel pinning, anti-downgrade SemVer checks, and zero unverified metadata returned on failure.
4. **Private-Network-Only Attended Remote Assistance (`telepane-desktop`)**: Rejects public and loopback endpoints, enforces ports `>= 1024`, requires explicit `100.64.0.0/10` overlay peer allowlist entries, decodes invitation keys into `zeroize::Zeroizing` buffers, and never returns or logs invitation secrets.
5. **Zero `innerHTML` & Strict CSP**: `launcher/` contains zero `innerHTML`/`outerHTML`/`document.write`/`eval` sinks, zero inline scripts/styles, and zero external CDN script tags.
6. **Orphan-Free Sidecar Lifecycle**: Managed `workdeck-server` child processes are cleanly terminated on `stop_local_server`, `Quit Workdeck`, `RunEvent::Exit`, and `Drop`.

## Development (`cargo tauri dev`)

1. Install platform WebView prerequisites (Xcode Command Line Tools on macOS, WebView2 on Windows, `libwebkit2gtk-4.1-dev` + `libayatana-appindicator3-dev` + `librsvg2-dev` on Linux) and the Tauri 2 CLI:

```bash
cargo install tauri-cli --version "^2" --locked
```

2. Build `workdeck-server` once from the repository root so the launcher automatically detects `target/debug/workdeck-server` (or `target/release/workdeck-server`):

```bash
cargo build -p workdeck-server
```

3. Run the native desktop app in development mode:

```bash
cd desktop-tauri
cargo tauri dev
```

## Checking, Linting & Testing the Desktop Crate

The root Cargo workspace excludes `desktop-tauri/src-tauri` so headless server CI stays independent of platform WebView toolchains. Run desktop checks directly inside `desktop-tauri/src-tauri/`:

```bash
cd desktop-tauri/src-tauri
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Release Packaging with Bundled `workdeck-server` Sidecar

1. Build the release `workdeck-server` binary for your target triple and place it under `desktop-tauri/src-tauri/binaries/workdeck-server-<target-triple>[.exe]`:

```bash
# Example on macOS Apple Silicon (aarch64-apple-darwin)
cargo build --release -p workdeck-server --target aarch64-apple-darwin
cp target/aarch64-apple-darwin/release/workdeck-server \
   desktop-tauri/src-tauri/binaries/workdeck-server-aarch64-apple-darwin
chmod +x desktop-tauri/src-tauri/binaries/workdeck-server-aarch64-apple-darwin
```

2. Build the native installer (`.dmg`, `.msi`, `.exe`, `.deb`, `.AppImage`) using the release sidecar overlay config:

```bash
cd desktop-tauri
cargo tauri build --config src-tauri/tauri.release.conf.json
```

## License

Dual-licensed under `MIT OR Apache-2.0`, matching the rest of Workdeck.
