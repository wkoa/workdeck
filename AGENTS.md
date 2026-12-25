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

## Article V — V4.0 Governance Charter & Dual-Layer Roadmap Truthfulness

1. **Three-Questions Governance Charter (`docs/GOVERNANCE-CHARTER-V4.md`)**: Every contributor and AI coding agent MUST uphold Workdeck × Trestle's three first-principles governance invariants in code, UI copy, docs, and tests:
   - **Goal Governance (`目标谁定义？`)**: Keep `G0–G1` human-defined (never auto-synthesized from notes/models), preserve monotonic parent narrowing across `G0–G5`, respect the detached anti-rollback authority anchor (`--authority-dir`), and **never** conflate `G0–G5` goal levels with `Cordon L0–L3` risk tiers (`POST /api/personal/goal-review` MUST keep `execution_authorization_issued = false`).
   - **Independent Verification (`错了谁发现？`)**: Freeze independent expectation inventories before execution, surface mismatches/omissions deterministically, keep rule execution / structural checks / human sign-off separate, and preserve unmeasured or missing fields explicitly as `unknown` / unset rather than fabricating zeros.
   - **Accountability & Cost Honesty (`代价谁承担？`)**: Enforce hard attempt ceilings, separate planned vs. self-reported human minutes (`0 ≠ unset`), **never infer zero total cost from local/free inference** (power, hardware wear, and unbilled costs remain `unknown`), **never conflate self-recorded internal ledger entries with verified external revenue receipts (`C04`/`C12`)**, and ensure RSI never mutates goal owners, authority scopes, budgets, holdouts, or acceptance criteria.
2. **Dual-Layer Roadmap Truthfulness**: `docs/roadmap.json`, `docs/ROADMAP.md`, and `docs/assets/roadmap.svg` MUST honestly separate **Track A · Engineering Delivery (`S1–S5`, `G40-01..G40-07`)** from **Track B · V4.0 Governance & 217-Node Human/Commercial Sign-Off Ledger (`V3.2 204 + V4.0 Delta 13`)**. **Never** convert passing automated tests, synthetic fixtures, or engineering feature delivery into real human sign-off counts or commercial completion percentages (`automated tests & engineering delivery ≠ real human sign-off ≠ verified commercial revenue`).
3. **Visual Roadmap Synchronization**: After every meaningful feature, charter, or sign-off update, update `docs/roadmap.json` with verified facts and run `python3 scripts/render_roadmap.py` to regenerate `docs/assets/roadmap.svg` and `docs/ROADMAP.md`. GitHub Actions CI enforces `python3 scripts/render_roadmap.py --check` so the visual Roadmap embedded in `README.md` on GitHub never drifts out of date.
