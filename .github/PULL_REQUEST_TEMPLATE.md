## Summary

<!-- Describe what this PR changes across workspace server, web/Tauri UI, or Android conference panel agent. -->

## Clean-Room & License Checklist

- [ ] 100% clean-room original code dual-licensed under `MIT OR Apache-2.0`
- [ ] Zero copyleft (`AGPL`/`GPL`/`LGPL`) code, crates, Gradle deps, or codecs (`x264`/GPL FFmpeg)
- [ ] Zero private artifacts (RFC 5737 / RFC 2606 placeholders and ephemeral keys only)
- [ ] Passes `scripts/check_leaks.py`, `scripts/check_licenses.py`, `scripts/check_public_readiness.py`
- [ ] Passes `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check licenses bans sources`
