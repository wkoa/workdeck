# Security Policy

## Reporting a Vulnerability

Please **do not** report security vulnerabilities in public GitHub issues.

Use GitHub's **Private Vulnerability Reporting** (Security Advisories) on this repository so maintainers can coordinate fixes prior to public disclosure.

## Security Boundaries

- All Rust crates enforce `unsafe_code = "forbid"` and forbid `.unwrap()` / `.expect()` / `panic!` in production code.
- Sensitive workspace and conference-panel actions (`L2HumanConsent`) require explicit single-use Ed25519 human approval tickets bound to canonicalized parameter digests; `L3Forbidden` actions (such as factory reset) are unconditionally hard-denied.
- Android conference panel silent OTA updates require Ed25519 signature verification, channel pinning, monotonic `versionCode` anti-downgrade checks, and pinned APK signing certificate SHA-256 fingerprints (`weir-manifest`).
- Remote control sessions block all touch/key/system-action input prior to explicit consent (`telepane-session`), reject cross-origin WebSocket hijacking (CSWSH), and release held touches/keys automatically on disconnect.
