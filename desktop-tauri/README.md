# Workdeck Desktop Shell Blueprint (Tauri 2)

This directory provides a clean-room **Tauri 2** desktop wrapper blueprint (`MIT OR Apache-2.0`) that packages the zero-build Web Operations & Office Console ([`../web/`](../web/)) together with [`cordon-tauri-bridge`](https://github.com/wkoa/trestle) into a native macOS, Windows, and Linux desktop application.

## Why This Directory Is a Blueprint (Not a Root Cargo Workspace Member)

The root Workdeck Rust workspace intentionally excludes native GUI/WebView crates (`tauri`, `webkit2gtk`, `wry`, `tao`) so that headless Linux CI, `cargo clippy`, `cargo test`, `cargo doc`, and `cargo deny` run deterministically without system GTK/WebKit headers.

When you are ready to build a native desktop binary locally or in a dedicated desktop release workflow, scaffold `src-tauri/` right next to [`tauri.conf.json`](./tauri.conf.json).

## Security Architecture & Trust Boundary

1. **Zero Key Material in WebView**: Ed25519 consent signing keys (`ConsentAuthority` / `ConsentSigner`), `ActionRegistry`, and the authoritative `ExecutionContext` remain exclusively inside Rust (`TauriCordonBridge`).
2. **Untrusted WebView Frontend**: `web/index.html`, `web/styles.css`, and `web/app.js` contain zero `innerHTML` / `outerHTML` / `document.write` / `eval` sinks and zero external CDN script loads.
3. **Strict Desktop CSP**: [`tauri.conf.json`](./tauri.conf.json) disables `withGlobalTauri`, blocks plugins (`object-src 'none'`), prevents framing (`frame-ancestors 'none'`), and restricts scripts/styles strictly to bundled first-party assets.
4. **Native `<dialog>` HITL Consent**: Sensitive `L2HumanConsent` actions pause inside Rust, emit `cordon://consent-requested` (or return `InvokeOutcome::ConsentRequired`), and require explicit human confirmation in `#consent-dialog` before Rust mints a single-use Ed25519 `ConsentTicket`.

## Local Desktop Packaging Steps

1. Install the Tauri 2 CLI and platform WebView prerequisites (Xcode Command Line Tools on macOS, WebView2 on Windows, `libwebkit2gtk-4.1-dev` on Linux):

```bash
cargo install tauri-cli --version "^2"
```

2. Run `workdeck-server` locally (or embed the `workdeck-core` + `cordon-tauri-bridge` state directly inside `src-tauri/src/main.rs`):

```bash
cargo run -p workdeck-server -- --demo --bind 127.0.0.1:8787
```

3. Create a local `desktop-tauri/src-tauri/` crate depending on `tauri = "2"`, `cordon-tauri-bridge`, and `workdeck-core`, exposing Tauri IPC commands that delegate directly to `TauriCordonBridge`:
   - `list_actions` -> `bridge.list_actions_for(&current_ctx)`
   - `invoke_action` -> `bridge.invoke(&current_ctx, action, params).await`
   - `resolve_consent` -> `bridge.resolve_consent(&current_ctx, decision).await`
   - `verify_audit_chain` -> `bridge.verify_audit_chain()`

4. Launch in development mode or bundle native installers:

```bash
cd desktop-tauri
cargo tauri dev
# or
cargo tauri build
```

## License

Dual-licensed under `MIT OR Apache-2.0`, matching the rest of Workdeck.
