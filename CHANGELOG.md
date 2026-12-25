# Changelog

All notable changes to Workdeck are documented in this file.

## [1.0.0] - 2026-12-25

General Availability (`1.0.0` GA) release of Workdeck across Server + Web/PWA, Native Desktop (Tauri 2), and Android Conference Panel Agent (`MIT OR Apache-2.0`), built on **`wkoa/trestle` `1.0.0`** (MSRV Rust `1.89`):

- **Foundation & Workspace Alignment (`Cargo.toml`, `wkoa/trestle` `1.0.0`)**:
  - Upgraded all `wkoa/trestle` foundation dependencies from `0.1.0` to **`1.0.0`** (including `workgraph-schema` `authority_log`, `weir-manifest`, `telepane-desktop`, `ferry-lan`, `base64 = "0.23"`, and the crate rename `agent-runtime-cli` → **`trestle-agent-cli`**).
  - Bumped workspace MSRV to Rust **`1.89`** while maintaining strict `unsafe_code = "forbid"`, `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"`, `clippy::panic = "deny"`, and zero copyleft dependencies.
- **Storage & Detached Anti-Rollback Persistence (`workdeck-storage`)**:
  - Added physically detached `DetachedAnchorStore` (`detached.rs`) enforcing lexical and canonical path isolation (`ensure_detached_from` / `StorageError::AuthorityAnchorConflict`) so `--authority-dir` can never equal, nest inside, or contain `--data-dir` (including across symlinks), with Unix `0700`/`0600` permissions, lock-protected atomic head writes, and fsynced append-only NDJSON record streams.
  - Added explicit storage schema versioning (`CURRENT_STORAGE_SCHEMA_VERSION = 1`, `validate_schema_version`) and single-lock `AtomicJsonStore::load_or_migrate` for automatic forward migration of legacy `v0.5.0` snapshots (`schema_version` `0 → 1`) with fail-closed rejection (`StorageError::UnsupportedSchemaVersion`) of unknown future versions.
- **Core Collaboration, Authority Anchor & Cryptographic Audit (`workdeck-core`)**:
  - Added `AuthorityAnchorManager` (`authority.rs`) backed by `workgraph_schema::authority_log` for Ed25519-signed heads and SHA-256 hash-chained `AuthorityRecord` streams outside `--data-dir`, exposing per-scope verification (`AuthorityScopeStatus`) and aggregated audits (`AuthorityAuditSummary`).
  - Added Inbound Enterprise Mail domain delivery (`InboundMailInput`, `MailDeliveryMode::SmtpInbound`, `deliver_inbound_mail`) with RFC 5322 `Message-ID` per-recipient idempotent deduplication, `In-Reply-To` thread continuation, strict CRLF/NUL/recipient/size validation (`1 MiB` body, `100` recipients, `32` attachments), and SHA-256 `Cordon` audit logging.
  - Added detailed SHA-256 audit hash-chain verification (`AuditChainVerification::verify_entries` / `WorkdeckState::verify_audit_chain_detailed`) returning `valid`, `total_entries`, `head_hash`, `broken_at_index`, and diagnostic `error`.
  - Maintained automatic forward compatibility from `v0.5.0` workspace snapshots (`schema_version` omitted / `0` / `1`) to `WORKSPACE_SCHEMA_VERSION = 2` while failing closed on unsupported future versions without mutating live state.
- **Personal & OPC Agent-Native V4 (`workdeck-core::personal`, `workdeck-server`)**:
  - Expanded versioned owner goal declarations to the full **`G0–G5`** hierarchy (`G0` Value → `G1` Mission → `G2` Strategy → `G3` Phase → `G4` Task → `G5` Action) with monotonic parent boundary containment, exact-version L2 approve/withdraw, and independent criteria retention at each level.
  - Integrated `AuthorityAnchorManager` into `Desk::goal_review_with_anchor` (`AnchoredGoalChainHost` driving `workgraph_schema::goal_chain::inspect_chain`) and `Desk::source_impact_with_anchor` (live `RevocationGraph` audit + rollback detection when a restored snapshot resurrects withdrawn notes or lags behind the detached authority head), returning `detached_authority_verified` or `rollback_detected`.
  - Preserved honest unanchored defaults (`currentness_unknown` / `independent_head_unavailable`, `can_resolve = false`) when `--authority-dir` is not configured, and guaranteed read-only goal review never auto-issues execution authorization (`execution_authorization_issued = false`).
- **Server, OpenAPI 3.1, Inbound Mail & HTTP Security (`workdeck-server`)**:
  - Added `--authority-dir` / `WORKDECK_AUTHORITY_DIR` detached authority anchor configuration with fail-closed startup separation checks against `--data-dir`.
  - Added authenticated Inbound Enterprise Mail Webhook (`POST /api/mail/inbound` supporting constant-time `X-Workdeck-Inbound-Token` or HMAC-SHA256 signed relay verification with live `/ws/workspace` inbox updates).
  - Added OpenAPI 3.1 machine-readable API discovery (`GET /api/openapi.json`), Cryptographic Audit Verification & SIEM Export (`GET /api/admin/audit/verify`, `GET /api/admin/audit/export`; legacy `GET /api/audit/verify` preserved), and backup endpoint (`GET /api/admin/backup` alongside `GET /api/admin/export`).
  - Strengthened HTTP browser isolation with `Clear-Site-Data: "cookies", "storage"` on `POST /api/auth/logout`, `Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Resource-Policy: same-origin`, per-request CSP nonces, and Service Worker delivery (`GET /sw.js`).
- **Web & Installable PWA (`web/`)**:
  - Added installable PWA Service Worker (`/sw.js`, `/manifest.webmanifest`, `/icon.svg`) alongside compiled-in single-binary embedding and zero-`innerHTML` bilingual (`中文` / `English`) UI across all 11 Team Office Suite modules and the Personal & OPC V4 workspace (`#today`).
- **Native Desktop Client — Tauri 2 (`desktop-tauri/`, `v1.0.0`)**:
  - Upgraded `workdeck-desktop` to **`v1.0.0`** with **`Weir`** Ed25519 signed release manifest verifier (`updater.rs` / `weir-manifest 1.0.0` / `verify_release_manifest` IPC), **`Telepane`** Attended Remote Assistance capability reporting and one-use `tp1/...` invite validation (`remote_assist.rs` / `telepane-desktop 1.0.0` on macOS & Windows with compile-safe Linux stub and `Zeroizing` secret buffers), and **`Ferry`** LocalSend v2 LAN Drop (`ferry-lan 1.0.0`).
  - Updated the zero-build bilingual launcher (`launcher/`) with `v1.0.0 GA` status and on-demand Weir & Telepane diagnostic panels.
- **Android Conference Panel Agent (`android-agent/`, `v1.0.0`, `versionCode = 10000`)**:
  - Upgraded `org.workdeck.panelagent` to **`versionName = "1.0.0"`**, **`versionCode = 10000`** with R8/ProGuard keep rules (`proguard-rules.pro`) preserving wire protocol DTOs, JNI `RustBridge`, and manifest components.
  - Added 24/7 WebSocket watchdog with bounded jittered exponential backoff (`ReconnectBackoffPolicy`: `1s → 60s ±20%`, raising `DEGRADED` status after `>= 5` consecutive failures and reporting `connection_degraded` / `consecutive_reconnect_failures` via `panel.health.inspect`).
  - Added hardened wireless Cast PIN lifecycle (`CastPinPolicy`: `SecureRandom` 6-digit PINs, 15-minute standby TTL auto-rotation, constant-time `MessageDigest.isEqual` verification, and 60-second lockout after 5 consecutive failures), backed by JVM unit tests (`ReconnectBackoffPolicyTest`, `CastPinPolicyTest`).
- **Deployment, Upgrade & CI/CD (`deploy/`, `Dockerfile`, `docker-compose.yml`, `.github/workflows/`, `docs/`)**:
  - Updated `Dockerfile`, `docker-compose.yml`, `deploy/docker-compose.prod.yml`, and `deploy/Caddyfile` to mount physically separate `workdeck_data` (`/var/lib/workdeck-data`) and `workdeck_authority` (`/var/lib/workdeck-authority`) volumes and forward `X-Forwarded-Proto`/`X-Forwarded-Host`/`X-Real-IP`.
  - Upgraded GitHub Actions CI & 3-platform release workflows (`actions/checkout@v7`, `setup-node@v7`, `setup-java@v6`, `setup-gradle@v5`, `upload-artifact@v7`, `download-artifact@v8`, `v1.0.0` default tag, `web/sw.js` syntax check, and `scripts/publish_crates.py` `1.0.0` staging).
  - Published [`docs/UPGRADING-TO-1.0.md`](docs/UPGRADING-TO-1.0.md), [`docs/API-REFERENCE.md`](docs/API-REFERENCE.md), and `1.0.0` GA updates across [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md), [`README.md`](README.md), and the V4 governance guides.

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
