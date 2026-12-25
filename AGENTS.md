# AGENTS.md — Workdeck Clean-Room Constitution

Workdeck is a **clean-room, open-source Agent-Native office workspace, wireless casting, and Android conference panel operations platform** dual-licensed under **`MIT OR Apache-2.0`**, built on top of [`wkoa/trestle`](https://github.com/wkoa/trestle).

Every contributor and AI coding agent MUST treat every commit, doc, fixture, issue, PR, and CI log as **public-by-default**.

---

## Article I — Strict Clean-Room & Full-Stack License Firewall (Non-Negotiable)

1. **Zero Copyleft & Zero Proprietary Code**: Never copy, paste, translate line-by-line, or import source code, assets, icons, configs, or Git history from any copyleft (`AGPL` / `GPL` / `LGPL`, e.g., RustDesk, GPL FFmpeg, x264) or proprietary repository.
2. **Rust Firewall**: Every direct and transitive Rust crate MUST pass `deny.toml` (`cargo deny check licenses bans sources`). Only crates from `crates.io` and pinned revisions of `https://github.com/wkoa/trestle` are permitted.
3. **Media / Casting Codec Firewall**: Never bundle GPL `x264` or GPL FFmpeg builds. Android video encoding/decoding MUST use platform `MediaCodec` APIs (AOSP Apache-2.0); Web/Desktop MUST use native browser/WebView WebCodecs/WebRTC/Canvas APIs.
4. **Android & Web Firewall**: Android Gradle dependencies MUST be strictly permissive (`Apache-2.0` / `MIT` / `BSD`, e.g., AndroidX, Kotlin, OkHttp, `kotlinx.serialization`). Web console assets use zero-build vanilla HTML/CSS/ES modules (or strictly audited MIT packages only).
5. **Dual-License Integrity**: Every crate and application component is dual-licensed under `MIT OR Apache-2.0`.

## Article II — Public-by-Default Zero-Leak Discipline

1. Never commit private organization names, proprietary product names, internal domains, RFC 1918 private IPs (`10/8`, `172.16/12`, `192.168/16`), personal emails, signing keystores (`*.jks`, `*.keystore`), or real production keys.
2. Use exclusively RFC 5737 / RFC 2606 placeholders (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`, `example.com`, `alice@example.com`, `org.workdeck.*`) and ephemeral keys in tests and demos.
3. Configure Git commits exclusively with a public handle and GitHub `noreply` email (`<id>+<user>@users.noreply.github.com`).

## Article III — Rust, Web & Android Security Invariants

1. **Rust Workspace Lints**: `unsafe_code = "forbid"`, `missing_debug_implementations = "warn"`, `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"`, `clippy::panic = "deny"`.
2. **Server-Side Trust Boundary**: Ed25519 signing keys (`ConsentAuthority`), `ActionRegistry`, and authoritative `ExecutionContext` live exclusively in Rust (`workdeck-server`). The Web/Tauri UI is treated as untrusted and never receives raw private keys or signing secrets.
3. **Web Security**: Zero `innerHTML` sinks; per-request cryptographic CSP nonces, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Resource-Policy: same-origin`, and strict server-side `Origin` header validation on browser WebSocket handshakes (CSWSH prevention).
4. **Android Device Owner Safety**: Silent APK installation MUST verify Ed25519 signature, update channel, monotonic `versionCode`, `package_name`, `min_sdk`, and pinned APK signing certificate SHA-256 via `weir-manifest` BEFORE invoking `PackageInstaller`. Remote input MUST remain blocked prior to explicit consent (`telepane-session::HostSession`) and cancel all active touches on disconnect (`SafeInputDispatcher`).

## Article IV — Required Checks Before Commit / Push

```bash
python3 scripts/check_leaks.py
python3 scripts/check_licenses.py
python3 scripts/check_public_readiness.py
python3 scripts/render_roadmap.py --check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo deny check licenses bans sources
```

## Article V — Visual Roadmap Synchronization

1. After every meaningful feature or milestone update, update `docs/roadmap.json` with honest, code-verified progress and run `python3 scripts/render_roadmap.py` to regenerate `docs/assets/roadmap.svg` and `docs/ROADMAP.md`.
2. GitHub Actions CI enforces `python3 scripts/render_roadmap.py --check` so the visual Roadmap embedded in `README.md` on GitHub never drifts out of date.
