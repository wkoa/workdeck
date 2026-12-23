# Workdeck

A clean-room, permissively dual-licensed (**`MIT OR Apache-2.0`**) **Agent-Native open-source office workspace, wireless casting, and Android conference panel operations platform**, built on [`wkoa/trestle`](https://github.com/wkoa/trestle).

> **Status**: Alpha (`v0.1.0` MVP) — End-to-end Rust workspace server + Web Operations Console (with `--demo` simulated Android panel), pure-Rust Android core (`workdeck-android-core`), clean-room Android Device Owner MDM / Cast Receiver / AccessibilityService Gradle project (`android-agent/`), and Tauri 2 desktop shell blueprint (`desktop-tauri/`).

---

## Why Workdeck?

Modern office collaboration suites lock **meeting-room display management, wireless casting, remote IT assistance, and AI agent approvals** behind expensive enterprise tiers or strong copyleft (`AGPL`) licenses. Workdeck combines them into one clean-room, self-hostable `MIT OR Apache-2.0` workspace:

- **Workspace Feed & Interactive Cards (`workgraph-schema`)**: Unified channels, messages, and typed `ApprovalRequest` / `SopProgress` / `AgentProposal` cards referencing canonical `workgraph://<kind>/<id>` entities.
- **Bidirectional Markdown / Block Docs (`workgraph-schema`)**: Edit human-readable Markdown or apply atomic optimistic-concurrency block patches with live `WorkspaceGraph` entity backlinks.
- **Zero-Trust `L0–L3` Action Bus & HITL Approvals (`cordon-core` + `cordon-tauri-bridge`)**: Every workspace and conference-panel operation shares one capability bus. High-risk `L2` actions mint single-use Ed25519 consent tickets strictly inside Rust; `L3` actions (such as factory reset) are unconditionally hard-denied; every decision is recorded in a tamper-evident SHA-256 hash chain.
- **Executable Living SOPs (`waybook-*`)**: Run version-controlled Markdown+YAML conference-panel triage and OTA SOPs with durable `human_gate` suspend/resume checkpoints.
- **Wireless Casting & Consent-First Android Panel Remote Control (`telepane-*`)**:
  - **Cast TO Panel (Permission-Free)**: Stream laptop/browser screens or demo slides over canonical 40-byte `TPVF` binary frames directly into the panel's full-screen `CastReceiverActivity` using a 6-digit cast code (zero Accessibility or MediaProjection permissions required on the panel).
  - **Remote Assist Panel (Consent-First)**: Stream panel video (`MediaProjection` + OS `MediaCodec`, zero GPL codecs) and inject multi-touch gestures + Android hardware keys (`Home`, `Back`, `Recents`, `Volume`, `Power`, `Wake`, `Input Source`) strictly after explicit consent, with automatic stuck-touch cancellation on disconnect.
- **Verified Silent Android APK OTA (`weir-manifest`)**: Device Owner MDM silent APK installs verify Ed25519 signature, channel pin, monotonic `versionCode`, `package_name`, `min_sdk`, and pinned APK signing certificate SHA-256 before invoking Android `PackageInstaller`.

---

## Repository Layout

| Path | Role | License |
| --- | --- | --- |
| `crates/workdeck-core` | Office workspace state, `L0–L3` panel action catalog, Waybook SOP runner, Weir Android OTA verifier, simulated demo panel (`unsafe_code = "forbid"`) | `MIT OR Apache-2.0` |
| `crates/workdeck-server` | Runnable `axum` HTTP + WebSocket server (`/ws/agent/{id}`, `/ws/console/{id}` with CSWSH Origin guard, per-request CSP nonce, `--demo` mode) | `MIT OR Apache-2.0` |
| `crates/workdeck-android-core` | Pure-Rust (`rlib` + `cdylib`, `unsafe_code = "forbid"`) Android Agent core ready for `cargo-ndk` | `MIT OR Apache-2.0` |
| `web/` | Zero-build modern Web Office & Conference Panel Operations Console (vanilla HTML/CSS/ES modules, native `<dialog>`, `color-scheme: light dark`, zero `innerHTML`) | `MIT OR Apache-2.0` |
| `android-agent/` | Clean-room Gradle Kotlin Android Agent (`org.workdeck.panelagent`): Device Owner MDM, `CastReceiverActivity`, `ScreenCaptureService`, `PanelAccessibilityService`, OkHttp WebSocket client | `MIT OR Apache-2.0` |
| `desktop-tauri/` | Tauri 2 desktop shell configuration blueprint wrapping `web/` | `MIT OR Apache-2.0` |

---

## Quick Start (One-Command Local Demo)

```bash
# Run the workspace server + Web Operations Console + simulated Android conference panel
cargo run -p workdeck-server -- --demo --bind 127.0.0.1:8787
```

Then open `http://127.0.0.1:8787` in your browser to test:
1. **Conference Panels & Casting**: View `panel-room-301`, request/approve consent, send multi-touch drags & Android hardware buttons (`Home`/`Back`/`Vol+`), start a 6-digit Wireless Cast session, cast demo slides or your browser screen to the panel, invoke `L0`/`L1`/`L2`/`L3` Cordon actions, and verify signed Android APK OTA manifests.
2. **Feed & Approvals**: Inspect `Workgraph` `ApprovalRequest` cards and resolve pending `L2` operations via native `<dialog>` Ed25519 approval prompts.
3. **Docs & Graph**: Import Markdown docs, apply atomic block patches, and explore `WorkspaceGraph` entity backlinks.
4. **Living SOPs & Audit Chain**: Execute `android-panel-triage` / `android-panel-ota`, approve suspended `human_gate` checkpoints, and cryptographically verify the SHA-256 audit chain.

### Local Verification & License Firewall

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

See [android-agent/README.md](android-agent/README.md) for Android APK build & `adb shell dpm set-device-owner` provisioning instructions, and [desktop-tauri/README.md](desktop-tauri/README.md) for Tauri 2 desktop packaging.

## License & Clean-Room Guarantee

- Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
- Strictly clean-room across Rust (`deny.toml`), Android Gradle (`scripts/check_licenses.py`), and media codecs (AOSP `MediaCodec` + browser WebCodecs/Canvas — **zero** AGPL/GPL/LGPL code, **zero** RustDesk code, **zero** GPL `x264`/FFmpeg bundles).
- See [AGENTS.md](AGENTS.md), [SECURITY.md](SECURITY.md), and [CONTRIBUTING.md](CONTRIBUTING.md).
