# Contributing to Workdeck

Thank you for contributing to Workdeck! Every contribution is dual-licensed under **MIT OR Apache-2.0**, clean-room original work only.

See [AGENTS.md](AGENTS.md) for the full Clean-Room & License Firewall rules.

## Local Checks

```bash
python3 scripts/check_leaks.py
python3 scripts/check_licenses.py
python3 scripts/check_public_readiness.py
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo deny check licenses bans sources
```
