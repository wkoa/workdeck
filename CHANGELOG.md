# Changelog

All notable changes to Workdeck are documented in this file.

## [0.5.0] - 2026-12-24

Complete Account Registration Closure, Built-in Enterprise Mail, Shared Team Drive, Message Read Receipts, and **In-App Server/Domain/Mail Configuration with Autonomous Agent Maintenance** (`MIT OR Apache-2.0`):

- **Complete Account Registration & Password Lifecycle (`workdeck-core`, `workdeck-server`, `web/`)**:
  - Admin-configurable `RegistrationPolicyConfig` (`InviteOnly` | `DomainAllowlist` | `Open`, allowed email domains, required 6-digit email verification code, default role).
  - Rate-limited 6-digit email verification (`POST /api/auth/register/request-code`, `POST /api/auth/register`), password reset (`POST /api/auth/password/{request-reset,reset}` with immediate bulk session revocation), and authenticated password change (`POST /api/auth/password/change`).
- **Built-in Enterprise Mail (Webmail) + Pure-Rust Async SMTP (`mail.rs`, `smtp.rs`, `view-mail`)**:
  - Full Webmail folders (`Inbox`, `Sent`, `Drafts`, `Starred`, `Archive`, `Trash`), attachments, RFC 5545 `.ics` calendar invites (`GET /api/calendar/events/{id}/ics` + `send_invites`), instant workspace-internal delivery, and live async SMTP outbound relay (`PlainLoopback`, `StartTls`, `ImplicitTls`, `AUTH PLAIN`, CRLF header-injection guard, RFC 5321 dot-stuffing).
  - One-click **Mail → Kanban Task** (`workgraph://mail/<id>`) and **Mail → Forward to Channel** bridges, plus global search indexing.
- **Shared Team Drive & Message Read Receipts (`drive.rs`, `messenger.rs`, `view-drive`)**:
  - Scoped shared folders (`Company` / `Department` / `Personal`), 64 MiB streaming uploads into Drive, file moves, download tracking, and live per-message read receipts (`POST /api/messages/{id}/read` + `/ws/workspace` `message_read`).
- **In-App Server, Domain & Mail Server Configuration + Autonomous Infra Agent (`infra.rs`, `infra_ops.rs`, `view-infra`)**:
  - Manage Mail Server (`InternalOnly` / `ExternalSmtp` / `ManagedMox` + live SMTP test), Managed Domains (`A`/`MX`/`SPF`/`DKIM`/`DMARC` auto-generation & 0–100 health audit + Cloudflare/Webhook DNS sync), and Managed Servers (live TCP/TLS/HTTP probes + signed service restart hooks) directly inside Workdeck.
  - **7 new `Cordon` `L0–L3` Infrastructure Actions** (`infra.server.diagnose`, `infra.domain.audit_dns`, `infra.mail.queue_inspect` at `L0`; `infra.domain.apply_dns`, `infra.mail.rotate_dkim`, `infra.server.restart_service` at `L2HumanConsent` Ed25519 approval; `infra.domain.delete_zone` permanently hard-denied at `L3Forbidden`) + **2 `Waybook` Living SOPs** (`infra-domain-mail-setup`, `infra-mail-dkim-rotation`) + bilingual Copilot natural language commands.
- **Self-Hosted MIT Mox Mail Server Template (`deploy/mox/`, `deploy/docker-compose.prod.yml`)**:
  - Added optional `--profile mail` deploying the `MIT`-licensed Mox all-in-one SMTP/IMAP/DKIM/DMARC/ACME mail server with zero copyleft dependencies.

## [0.4.0] - 2026-12-23

Enterprise-scale Feishu/DingTalk integrations, zero-trust LLM Copilot, 2FA/OIDC security, streaming attachments, and real-device Android H.264/QR provisioning (`MIT OR Apache-2.0`):

- **Storage, Streaming Blobs & TOTP 2FA (`workdeck-storage`)**:
  - 64 MiB streaming binary uploads (`BlobStore::put_from_reader`) with incremental SHA-256 + RFC 9110 `Range` / `206 Partial Content` downloads (`POST /api/files/stream`, `GET /api/files/{blob_id}`).
  - Pure-Rust RFC 6238 HMAC-SHA1 TOTP 2FA (`TotpSecret` with `ZeroizeOnDrop`, ±1 step clock skew, constant-time verify, `otpauth://` URI) + single-use recovery codes.
  - Crash-safe WAL journal compaction (`compact_snapshot`) and storage diagnostics (`StorageStats`).
- **Enterprise Integrations, Webhooks, LLM Copilot & OIDC (`workdeck-core`, `workdeck-server`)**:
  - Feishu/Lark (`text`/`post`/`interactive`), DingTalk (`text`/`markdown`), and Workdeck incoming bot webhooks (`POST /api/hooks/in/{token}` with optional HMAC-SHA256 verification) + SSRF-hardened signed outgoing event webhooks (`X-Workdeck-Signature-256`) with delivery history and test ping.
  - Pluggable OpenAI-compatible / Ollama / vLLM LLM Copilot (`GET/PUT /api/admin/llm`, `POST /api/admin/llm/test`) whose tool calls execute strictly through `Cordon` `L0–L2` (`L3Forbidden` actions never exposed; `L2` triggers real Ed25519 approval cards), with graceful fallback to the deterministic bilingual engine.
  - Enterprise OIDC SSO (`GET/PUT /api/admin/sso`, `GET /api/auth/oidc/{start,callback}`) with RFC 7636 PKCE `S256`, `state`/`nonce` CSRF cookie binding, email linking, auto-provisioning, and `admin_groups` role mapping.
  - Verified backup hot-swap restore (`POST /api/admin/restore`), WAL compaction (`POST /api/admin/compact`), cursor message pagination (`?before=&limit=`), Prometheus `/metrics` exposition, and Android `workdeck-panel-provision-v1` bundle generator.
- **Enterprise Web Console (`web/`)**:
  - Streaming raw binary attachment upload, "Load older messages" cursor pagination, native `<dialog>` TOTP 2FA enrollment + login 2FA/SSO flow, Copilot live engine badge, Admin Enterprise Integrations console (LLM, Incoming/Outgoing Webhook Bots, OIDC SSO, Storage Compaction & Verified Backup Restore), and Android Panel Provisioning Bundle dialog.
- **Android Conference Panel Agent (`v0.4.0`, `versionCode = 4`) & TURN Deployment (`android-agent/`, `deploy/`)**:
  - One-tap `workdeck-panel-provision-v1` provisioning JSON/QR import in `MainActivity` + OTA trust pin persistence.
  - Pure-Kotlin H.264 Annex-B NAL inspector (`H264FrameInspector`) and `MediaCodec` `csd-0`/`csd-1` SPS/PPS keyframe readiness in `CastReceiverActivity`.
  - Turnkey `coturn` TURN relay config (`deploy/coturn/turnserver.conf`) + optional Docker Compose `--profile turn` for corporate NAT traversal.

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
