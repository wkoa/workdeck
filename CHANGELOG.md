# Changelog

All notable changes to Workdeck are documented in this file.

## [0.3.0] - 2026-12-23

Three-platform release-ready milestone (**Server + Web/PWA**, **Native Desktop Tauri 2**, and **Android Conference Panel Agent APK**) under `MIT OR Apache-2.0`:

- **Single-Binary Server & Hardening (`workdeck-server`, `workdeck-core`)**:
  - Compiled-in embedded Web UI fallback (`index.html`, `styles.css`, `app.js`, `manifest.webmanifest`, `icon.svg`) with 3-tier resolution (`--web-dir` -> `<exe_dir>/web` -> embedded), deterministic SHA-256 `ETag` / `304 Not Modified`, and `GET /api/version` runtime diagnostics.
  - Pure-Rust bounded-memory sliding-window `AuthRateLimiter` returning `429 Too Many Requests` + `Retry-After` on `/api/auth/{login,register,setup}`.
  - Channel rename/topic update (`PATCH /api/channels/{id}`) and calendar meeting reschedule (`PATCH /api/calendar/events/{id}`) with `409 Conflict` room double-booking guard and live `/ws/workspace` broadcasts.
- **Web & Mobile PWA Upgrades (`web/`)**:
  - Installable PWA manifest + vector icon (`/manifest.webmanifest`, `/icon.svg`) and accessible `< 960px` off-canvas mobile navigation drawer (`inert`, focus return, 44px touch targets).
  - Native HTML5 Kanban drag-and-drop alongside accessible keyboard controls, pure-DOM safe rich message formatting (inline code, bold, `@mentions`, validated `http/https` links with zero `innerHTML`), opt-in browser notifications, `Cmd/Ctrl+Enter` shortcuts, inline channel/meeting editors, and bounded exponential WebSocket reconnect backoff.
- **Native Desktop Application (`desktop-tauri/`)**:
  - Full standalone **Tauri 2** desktop client (`workdeck-desktop`, `unsafe_code = "forbid"`) for macOS (Apple Silicon & Intel), Windows, and Linux with bilingual launcher, system tray menu, saved self-hosted server profiles, live reachability probe, and bundled local `workdeck-server` sidecar launcher.
- **Android Conference Panel Agent & 3-Platform Release Pipeline (`android-agent/`, `.github/workflows/`)**:
  - Bumped `org.workdeck.panelagent` to `v0.3.0` (`versionCode = 3`), optional CI env-var release signing config, and Gradle CI verification (`testDebugUnitTest`, `assembleDebug`, `assembleRelease`).
  - Added automated unified 3-platform release workflow (`.github/workflows/release.yml`) assembling Server+Web archives, Tauri 2 Desktop installers with bundled sidecars, Android APKs, and unified `SHA256SUMS.txt`.

## [0.2.0] - 2026-12-23

Complete out-of-the-box Agent-Native office workspace release (`MIT OR Apache-2.0`):

- **Embedded Pure-Rust Persistence & Security (`workdeck-storage`)**: Crash-safe atomic snapshots + WAL, PBKDF2-SHA256 passwords, HMAC-SHA256 `HttpOnly` session cookies, content-addressed safe blob store (forced `attachment` for active types), and CJK + English full-text search.
- **Full Office Domain (`workdeck-core` & `workdeck-server`)**:
  - Organization directory, departments, RBAC roles, invite tokens, first-run Setup Wizard, and `--demo` persona switcher.
  - Real-time Team Messenger (`/ws/workspace`) with public/private channels, 1:1 DMs, threaded replies, emoji reactions, file attachments, soft-delete, typing indicators, and online presence.
  - Collaborative Docs & Wiki with spaces, interactive block editing, revision history, document comments, and `WorkspaceGraph` entity backlinks.
  - 4-column Kanban Task Board with assignees, priorities, due dates, and entity links.
  - Unified Approvals Center combining multi-stage OA workflows (Leave/Expense/Procurement/Access) with `Cordon` `L2HumanConsent` Ed25519 HITL tickets in one SHA-256 audit chain.
  - Team Calendar with conflict-checked conference-room panel booking (`409 Conflict`), RSVP, and built-in multi-party **WebRTC Video / Audio / Screen-Share Meeting Room** signaling (`/ws/meeting/{id}`).
  - Bilingual Workdeck AI Copilot (`POST /api/copilot/chat`) + external JSON-RPC 2.0 **MCP Gateway (`POST /api/mcp`)**.
- **Bilingual (`中文` / `English`) Feishu/DingTalk-Class Web UI (`web/`)**: 8-module navigation rail, `Cmd/Ctrl+K` global search, native `<dialog>` approvals & auth, built-in WebRTC meeting room UI, interactive conference panel casting/touch canvas, and responsive audit table.
- **Production Deployment (`deploy/`, `docs/DEPLOYMENT.md`)**: Single-binary `--data-dir` mode and Docker Compose + Caddy automatic HTTPS template.

## [0.1.0] - 2026-12-23

Initial clean-room MVP of `workdeck-core`, `workdeck-server`, `workdeck-android-core`, `android-agent`, `web/`, and `desktop-tauri/` pinned to `wkoa/trestle@1aae705`.
