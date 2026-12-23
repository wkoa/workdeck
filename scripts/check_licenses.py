#!/usr/bin/env python3
"""Full-stack permissive license audit for Workdeck (Rust, Android Gradle, Web).

Verifies:
1. Android Gradle dependencies only reference approved permissive ecosystems
   (AndroidX, Kotlin, OkHttp, JUnit) with zero GPL/AGPL/LGPL or x264/FFmpeg bundles.
2. Web console assets contain zero `innerHTML` / `outerHTML` / `document.write` / `eval` sinks
   and zero unapproved external CDN script loads.
3. Workspace Cargo crates inherit `license.workspace = true` (`MIT OR Apache-2.0`).
"""

from __future__ import annotations

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent

ALLOWED_GRADLE_PREFIXES = (
    "androidx.",
    "org.jetbrains.kotlin",
    "org.jetbrains.kotlinx",
    "com.squareup.okhttp3:",
    "junit:junit:",
)

GRADLE_DEP_RE = re.compile(
    r'(?:implementation|api|testImplementation|androidTestImplementation)\s*\(\s*"([^"]+)"\s*\)'
)

FORBIDDEN_WEB_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("innerHTML-sink", re.compile(r"\.innerHTML\b")),
    ("outerHTML-sink", re.compile(r"\.outerHTML\b")),
    ("document-write-sink", re.compile(r"\bdocument\.write\b")),
    ("eval-sink", re.compile(r"\beval\s*\(")),
    ("external-cdn-script", re.compile(r"<script[^>]+src\s*=\s*['\"]https?://", re.IGNORECASE)),
]


def check_gradle_deps() -> list[str]:
    issues: list[str] = []
    for gradle in sorted(ROOT.glob("android-agent/**/*.gradle.kts")):
        rel = gradle.relative_to(ROOT).as_posix()
        text = gradle.read_text(encoding="utf-8", errors="replace")
        for match in GRADLE_DEP_RE.finditer(text):
            coord = match.group(1)
            if not coord.startswith(ALLOWED_GRADLE_PREFIXES):
                issues.append(
                    f"{rel}: unapproved Android Gradle dependency '{coord}' "
                    "(add only audited Apache-2.0/MIT dependencies)"
                )
    return issues


def check_web_hygiene() -> list[str]:
    issues: list[str] = []
    for web_dir in (ROOT / "web", ROOT / "desktop-tauri" / "launcher"):
        if not web_dir.is_dir():
            continue
        for path in sorted(web_dir.rglob("*")):
            if not path.is_file() or path.suffix not in {".html", ".js", ".mjs", ".css"}:
                continue
            rel = path.relative_to(ROOT).as_posix()
            text = path.read_text(encoding="utf-8", errors="replace")
            for line_no, line in enumerate(text.splitlines(), start=1):
                for name, pat in FORBIDDEN_WEB_PATTERNS:
                    if pat.search(line):
                        issues.append(f"{rel}:{line_no}: forbidden web pattern '{name}'")
    return issues


def check_rust_manifests() -> list[str]:
    issues: list[str] = []
    for manifest in sorted(ROOT.glob("crates/*/Cargo.toml")):
        rel = manifest.relative_to(ROOT).as_posix()
        text = manifest.read_text(encoding="utf-8", errors="replace")
        if "license.workspace = true" not in text:
            issues.append(f"{rel}: must inherit license.workspace = true")
        if "[lints]" not in text or "workspace = true" not in text.split("[lints]", 1)[-1]:
            issues.append(f"{rel}: must inherit [lints] workspace = true")
    desktop_manifest = ROOT / "desktop-tauri" / "src-tauri" / "Cargo.toml"
    if desktop_manifest.is_file():
        rel = desktop_manifest.relative_to(ROOT).as_posix()
        text = desktop_manifest.read_text(encoding="utf-8", errors="replace")
        if 'license = "MIT OR Apache-2.0"' not in text:
            issues.append(f"{rel}: must declare license = \"MIT OR Apache-2.0\"")
        if 'unsafe_code = "forbid"' not in text:
            issues.append(f"{rel}: must enforce unsafe_code = \"forbid\"")
    return issues


def main() -> int:
    issues = check_gradle_deps()
    issues.extend(check_web_hygiene())
    issues.extend(check_rust_manifests())
    if issues:
        print("Full-stack license & web security audit FAILED:", file=sys.stderr)
        for item in issues:
            print(f"  - {item}", file=sys.stderr)
        return 1
    print("Full-stack license & web security audit passed (Rust, Android Gradle, Web).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
