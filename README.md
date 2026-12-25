# Workdeck `1.0.0` GA

A clean-room, permissively dual-licensed (**`MIT OR Apache-2.0`**) **Agent-Native open-source office suite, WebRTC meeting platform, wireless casting hub, Android conference panel operations console, and Personal/OPC governed workspace**, built on [`wkoa/trestle` `1.0.0`](https://github.com/wkoa/trestle).

Designed so **individuals, one-person companies (OPCs), and teams of 5 to 500+ people can self-host an open-source Feishu / DingTalk alternative out of the box** with zero external database setup, zero copyleft lock-in, cryptographic anti-rollback governance, and built-in zero-trust AI safety.

---

## Visual Roadmap & Live Progress

[![Workdeck Visual Roadmap](docs/assets/roadmap.svg)](docs/ROADMAP.md)

> Auto-generated from [`docs/roadmap.json`](docs/roadmap.json) via `python3 scripts/render_roadmap.py` and verified on every CI run. See **[`docs/ROADMAP.md`](docs/ROADMAP.md)** for the full stage-by-stage breakdown and Mermaid flowchart.

---

## Two Integrated Pillars in `1.0.0` GA

### Pillar 1 — Team Office Suite (11 Modules + 3 Platforms)

| Suite Pillar | Capabilities in Workdeck `1.0.0` GA |
| --- | --- |
| **1. Real-Time Team Messenger** | Public/Private Channels, 1:1 Direct Messages, Threaded Replies, Emoji Reactions, live **Read Receipts** (`message_read`), **64 MiB Streaming File Attachments** with incremental SHA-256 + RFC 9110 `Range` `206` downloads, Cursor Pagination (`?before=&limit=`), `@mentions`, Online Presence & Typing Indicators via `/ws/workspace`, live `Workgraph` Interactive Cards, plus **Feishu / DingTalk-Compatible Incoming & Signed Outgoing Webhook Bots** |
| **2. Enterprise Mail (Webmail + SMTP + Inbound)** | Built-in Webmail (`Inbox`/`Sent`/`Drafts`/`Starred`/`Archive`/`Trash`), pure-Rust async **SMTP (`STARTTLS`/`SMTPS`)**, **Inbound Enterprise Mail Webhook (`POST /api/mail/inbound`)** with constant-time token or HMAC-SHA256 verification and RFC 5322 `Message-ID` deduplication / `In-Reply-To` threading, RFC 5545 `.ics` invites, and one-click **Mail → Kanban Task** & **Mail → Forward to Channel** bridges |
| **3. Shared Team Drive** | Scoped folders (`Company` / `Department` / `Personal`) backed by 64 MiB streaming deduplicated content-addressed blobs with forced `attachment` disposition for active MIME types and download tracking |
| **4. Collaborative Docs & Wiki** | Document Spaces, bidirectional Markdown / Structured Block editor (`Heading`, `Paragraph`, `Checklist`, `CodeFence`, `Callout`, `EntityEmbed`), atomic optimistic-concurrency patching, revision history, comments, and `WorkspaceGraph` entity backlinks |
| **5. Tasks & Kanban Boards** | 4-column Kanban (`Backlog`, `In Progress`, `In Review`, `Done`) with native drag-and-drop and keyboard controls, assignees, priority tiers, due dates, filters, and entity cross-links (`workgraph://task/<id>`) |
| **6. Unified Approvals & Cryptographic Audit** | Multi-stage OA workflows (Leave / Expense / Procurement / System Access) + `Cordon` `L2HumanConsent` Ed25519 single-use technical approvals + unconditional `L3Forbidden` hard-deny, all chained into one tamper-evident SHA-256 audit log with **`GET /api/admin/audit/verify`** and **`GET /api/admin/audit/export`** |
| **7. Calendar, Room Booking & WebRTC Meetings** | Team scheduling, conference-room panel booking (`workgraph://endpoint/<panel-id>`) with `409 Conflict` double-booking defense, RSVP + `.ics` export, built-in multi-party **WebRTC Video / Audio / Screen-Share Meetings** (`/ws/meeting/{id}`), and optional BSD-3-Clause `coturn` TURN relay (`--profile turn`) |
| **8. Android Conference Panel Agent (`v1.0.0`)** | Production Device Owner MDM agent (`org.workdeck.panelagent`, `v1.0.0`, `versionCode = 10000`) with 24/7 WebSocket **Watchdog Bounded Exponential Backoff** (`1s→60s ±20%`, `DEGRADED` alerting), automatic boot recovery, hardened 6-digit **Wireless Cast PIN Rotation & Brute-Force Lockout** (15-min standby TTL, constant-time verify, 60s lockout after 5 failures), 40-byte `TPVF` H.264/JPEG casting, consent-first `Telepane` touch/hardware control, and Ed25519 + `versionCode` + signing-cert pinned silent APK OTA (`Weir`) |
| **9. AI Copilot, Living SOPs, MCP & OpenAPI 3.1** | Bilingual (EN / 中文) Copilot + pluggable OpenAI-compatible / Ollama / vLLM backend strictly gated by `Cordon` `L0–L3` (`L2` Ed25519 approval cards; `L3` never exposed), `Waybook` executable Markdown+YAML SOPs with durable `human_gate` checkpoints, JSON-RPC 2.0 **MCP Gateway (`POST /api/mcp`)**, and machine-readable **OpenAPI 3.1 (`GET /api/openapi.json`)** |
| **10. In-App Server, Domain & Mail Ops** | Manage **Servers**, **Domains** (`A`/`MX`/`SPF`/`DKIM`/`DMARC` auto-generation, 0–100 health audit, Cloudflare/Webhook DNS push), and **Mail Servers** (External SMTP or `--profile mail` **MIT Mox**) directly in-app; 7 `Cordon` infra actions + 2 `Waybook` Living SOPs (`infra-domain-mail-setup`, `infra-mail-dkim-rotation`), with `infra.domain.delete_zone` permanently hard-denied at `L3Forbidden` |
| **11. Directory, Auth/2FA/SSO & Zero-Config Persistence** | First-run Setup Wizard, Invite-Only / Domain-Allowlist / Open self-registration with 6-digit email verification codes, password reset/change, PBKDF2-SHA256, RFC 6238 TOTP 2FA + recovery codes, Enterprise OIDC SSO (PKCE `S256`), Department Tree, RBAC, CJK+EN `Cmd/Ctrl+K` Global Search, crash-safe `--data-dir` store with automatic `schema_version` forward migration & WAL compaction, verified backup/restore, Prometheus `/metrics`, per-request CSP nonces, `COOP`/`CORP`, and `Clear-Site-Data` on logout |

**Three Native & Web Platforms (`1.0.0` GA):**
- **Web & Installable PWA (`web/`, `/sw.js`)**: Zero-build bilingual (`中文` / `English`) vanilla HTML/CSS/ES-module workspace with Service Worker (`/sw.js`), manifest (`/manifest.webmanifest`), responsive mobile drawer, zero `innerHTML`, and compiled-in single-binary fallback.
- **Native Desktop Client (`desktop-tauri/`, `v1.0.0`)**: Standalone **Tauri 2** app (`workdeck-desktop`) for macOS, Windows, and Linux with bundled `workdeck-server` sidecar, system tray, remote team profiles, **`Weir`** Ed25519 Signed Release Manifest Verifier, **`Telepane`** Attended Remote Assistance capability & invitation validator, and **`Ferry`** LocalSend v2 LAN Drop.
- **Android Conference Panel Agent (`android-agent/`, `v1.0.0`, `versionCode = 10000`)**: Clean-room Kotlin/Gradle APK (`org.workdeck.panelagent`) + optional Rust JNI core (`workdeck-android-core`).

---

### Pillar 2 — Personal Assistant (Local oMLX) & OPC Agent-Native Workspace (V2–Stage 5)

Available under **Today** (`/#today`) for single-owner daily personal assistant workflows and One-Person Company (OPC) governance. Private endpoints never project into MCP or Copilot and always return `Cache-Control: private, no-store`:

- **General Local `oMLX` Agent Desk & Approval-Gated Actions**: Loopback-only (`127.0.0.1` / `localhost` / `[::1]`) local `oMLX` discovery (`GET /v1/models`) and multi-model execution across 7 daily/OPC task kinds (Daily Briefing, Draft Doc, Email Reply, Meeting Follow-up, Research Memo, OPC Deal Proposal, Custom) with cross-module context (Notes, Mail, Docs, Tasks, Calendar, OPC Deals) and 5 real reviewable actions (`CreateReminder`, `SaveDoc`, `CreateMailDraft`, `CreateKanbanTask`, `RecordOpcCashflow`) gated by explicit human approval (graceful deterministic fallback when `oMLX` is offline).
- **Proactive Personal Assistant Rhythm**: 30-second background reminder scheduler pushing real-time `assistant_reminder_due` events over `/ws/workspace` (browser Notification + in-app toast), recurring reminders, one-click morning/evening briefings, one-click **Send to oMLX** bridges from Mail & Docs, and global `Cmd/Ctrl+Shift+N` quick-jump shortcut.
- **OPC Client Pipeline & Hash-Chained Cashflow Ledger**: 6-stage solo-founder CRM (`Lead → Proposal → Active → Delivered → Paid / Lost`), SHA-256 hash-chained revenue/expense ledger with automatic receivable & multi-currency P&L rollup, and local `oMLX` token accounting.
- **Private Inbox & Holdout-Evaluated Categorization**: Save-first private notes that work completely without a model; holdout-evaluated personal categorization rules before explicit L2 enablement and L2 Forget cleanup.
- **Governed OPC Operating Rounds, Independent Expectations & Previews (V4)**: Approve frozen internal goals and bounded attempt budgets, track omitted registered work, compare settled rounds, and preview source withdrawal impact.
- **Full `G0–G5` Owner Goal Chains & Detached Ed25519 Anti-Rollback Authority Anchor (`--authority-dir`)**: Declare versioned `G0` (Value) → `G5` (Action) goal hierarchies backed by a physically separate `--authority-dir` (`WORKDECK_AUTHORITY_DIR`, auto-provisioned as sibling `authority-anchor/` by Desktop Tauri 2 and `scripts/start_personal.command`) that detects snapshot rollbacks (`detached_authority_verified` / `rollback_detected`) and fails closed on withdrawal or rewind.

---

## Quick Start

### 1. Instant Local Demo (`--demo`, 30 Seconds)

```bash
cargo run -p workdeck-server -- --demo --bind 127.0.0.1:8787
```

Open `http://127.0.0.1:8787` (or `http://127.0.0.1:8787/#today` for the Personal & OPC Workspace). Includes pre-seeded channels, docs, Kanban tasks, multi-stage OA approvals, room bookings, simulated Android panel (`panel-room-301`), Bilingual UI (`中文` / `English`), and instant Demo Persona Switcher (`Alice · Admin`, `Bob · Member`, `Carol · IT Ops`).

### 2. Persistent Production Single-Binary (`--data-dir` + Detached `--authority-dir`)

```bash
cargo build --release -p workdeck-server
sudo install -d -m 0750 /var/lib/workdeck-data
sudo install -d -m 0700 /var/lib/workdeck-authority
./target/release/workdeck-server \
  --bind 127.0.0.1:8787 \
  --web-dir ./web \
  --data-dir /var/lib/workdeck-data \
  --authority-dir /var/lib/workdeck-authority
```

Open `http://127.0.0.1:8787`, complete the First-Run Setup Wizard to create your organization and `Owner` account, and keep `/var/lib/workdeck-authority` isolated from `/var/lib/workdeck-data` backups so restored snapshots cannot silently rewind authority state.

### 3. Production HTTPS + WSS (Docker Compose + Caddy Auto-TLS)

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml up -d --build
```

Provisions Caddy automatic HTTPS/WSS alongside `workdeck-server` with two separate volumes (`workdeck_data` and `workdeck_authority`). Add `--profile mail` for self-hosted **MIT Mox** enterprise email and/or `--profile turn` for BSD-3-Clause **coturn** WebRTC NAT traversal.

---

## Documentation Index

### Deployment, Upgrade & API
- **[Deployment Guide (`1.0.0`)](docs/DEPLOYMENT.md)** — Single-binary, Docker Compose + Caddy TLS, `--authority-dir` anti-rollback rules, Mox enterprise mail, `POST /api/mail/inbound`, TURN, Android MDM, MCP, audit verification, and HTTP security headers.
- **[Upgrading from `v0.5.0` to `v1.0.0` GA](docs/UPGRADING-TO-1.0.md)** — Pre-upgrade backup checklist, automatic `schema_version` forward migration, `--authority-dir` provisioning, Android/Desktop upgrades, and `wkoa/trestle 1.0.0` / `trestle-agent-cli` consumer notes.
- **[HTTP & WebSocket API Reference](docs/API-REFERENCE.md)** — Complete practical reference across Discovery/OpenAPI/PWA, Auth/2FA/OIDC, Team Collaboration, Inbound Mail, Real-Time WebSockets, Conference Panels, Copilot/SOPs/Infra/MCP, Personal & OPC V4, and Admin Audit/Backup.
- **[Android Conference Panel Agent (`v1.0.0`)](android-agent/README.md)** — Device Owner MDM, 24/7 watchdog backoff, Cast PIN rotation/lockout, H.264/JPEG `TPVF` wire protocol, and Weir OTA verification.
- **[Native Desktop Client — Tauri 2 (`v1.0.0`)](desktop-tauri/README.md)** — Sidecar launcher, system tray, Weir Ed25519 manifest verifier, Telepane attended remote assist, and Ferry LAN Drop.
- **[Self-Hosted MIT Mox Mail Setup](deploy/mox/README.md)** — Optional `--profile mail` deployment and DNS checklist.

### Personal & OPC Agent-Native Guides (V2–V4)
- **[V4 · Owner Goals (`G0–G5`), Explicit Dates & Detached Authority Anchor](docs/AGENT-NATIVE-V4-GOALS-DATES.md)** — Accountable versioned goal chains, explicit RFC 3339 `as_of` signoff inspection, and `--authority-dir` verification.
- **[V4 · Source Withdrawal Impact Preview](docs/AGENT-NATIVE-V4-SOURCE-IMPACT.md)** — Metadata-only withdrawal impact and detached `RevocationGraph` rollback detection.
- **[V4 · Comparable Observations & Governed Improvement Previews](docs/AGENT-NATIVE-V4-EVIDENCE-PREVIEWS.md)** — Read-only round comparison and replay previews without activation or billing.
- **[V4 · Intent Previews & Independent Expectation Inventories](docs/AGENT-NATIVE-V4-EXPECTATIONS.md)** — Source-linked intent previews and reconciliation of omitted registered work.
- **[V4 · Governed OPC-001 Operating Rounds](docs/AGENT-NATIVE-V4-GOVERNED-ROUND.md)** — Frozen internal obligations, attempt caps, and separate human acceptance.
- **[V3.2 · OPC-001 Operating Rounds](docs/AGENT-NATIVE-V32.md)** — Bounded operating rounds and carry-forward evidence review.
- **[V3.1 · Local Inbox & Self-Operation Workflow](docs/AGENT-NATIVE-V31.md)** — Save-first private inbox, optional loopback model suggestions, and holdout rule review.
- **[V2 · Personal Workspace & Versioned Improvement Guide](docs/AGENT-NATIVE-V2.md)** — Data directory upgrade guidance and recursive improvement replay basics.

---

## Repository Layout

| Path | Role |
| --- | --- |
| `crates/workdeck-storage` | Pure-Rust crash-safe atomic snapshot & WAL store with automatic `schema_version` migration, physically detached `DetachedAnchorStore`, PBKDF2-SHA256 passwords, HMAC-SHA256 sessions, RFC 6238 TOTP 2FA, 64 MiB streaming blob store, CJK+EN full-text search (`unsafe_code = "forbid"`) |
| `crates/workdeck-core` | Office collaboration engine (Org/RBAC, Messenger, Enterprise Mail + Inbound delivery, Shared Drive, Docs, Kanban, Multi-Stage OA Approvals, Calendar, Copilot, Infra Ops), `AuthorityAnchorManager`, detailed SHA-256 `AuditChainVerification`, Personal/OPC V4 (`G0–G5` goals, dated previews, source impact), Conference Panel Actions, Waybook SOPs, Weir OTA (`unsafe_code = "forbid"`) |
| `crates/workdeck-server` | Self-hostable `axum` HTTP + WebSocket server (`/ws/workspace`, `/ws/meeting/{id}`, `/ws/agent/{id}`, `/ws/console/{id}`, `/api/mcp`, `/api/openapi.json`, `/api/mail/inbound`, `/api/admin/audit/{verify,export}`, `/sw.js`) with `--authority-dir`, per-request CSP nonces, `COOP`/`CORP`, `Clear-Site-Data` on logout, and CSWSH Origin protection |
| `crates/workdeck-android-core` | Pure-Rust (`rlib` + `cdylib`, `unsafe_code = "forbid"`) Android Agent core ready for `cargo-ndk` |
| `web/` | Zero-build bilingual (`中文` / `English`) installable PWA Web Workspace & Operations Console (`index.html`, `app.js`, `personal.js`, `sw.js`, `manifest.webmanifest`, `icon.svg`; compiled into `workdeck-server` for single-binary runs; zero `innerHTML`) |
| `android-agent/` | Clean-room Gradle Kotlin Android Conference Panel Agent (`org.workdeck.panelagent` `v1.0.0`, `versionCode = 10000`, Device Owner MDM + Boot Recovery + Watchdog Backoff + Cast PIN Rotation/Lockout + H.264/JPEG + Accessibility + MediaProjection + Weir OTA + R8/ProGuard) |
| `desktop-tauri/` | Native **Tauri 2** desktop application (`workdeck-desktop` `v1.0.0`, macOS/Windows/Linux installers, system tray, bundled `workdeck-server` sidecar, Weir Ed25519 manifest verifier, Telepane attended remote assist, Ferry LAN Drop) |
| `deploy/` | Turnkey Docker Compose + Caddy automatic HTTPS production config with separate `workdeck_data` & `workdeck_authority` volumes, plus optional `--profile mail` (MIT Mox) and `--profile turn` (coturn) |
| `.github/workflows/` | Automated CI & 3-platform release pipeline publishing Server+Web archives, Desktop installers with sidecars, Android APKs, and unified `SHA256SUMS.txt` |

---

## License & Clean-Room Guarantee

- Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option (MSRV: Rust `1.89`).
- Full-stack clean-room firewall enforced by `deny.toml` (`cargo-deny`), `scripts/check_licenses.py`, `scripts/check_leaks.py`, and `scripts/check_public_readiness.py`: **zero** AGPL/GPL/LGPL code, **zero** RustDesk code, **zero** GPL `x264`/FFmpeg bundles (Android uses OS `MediaCodec`; browsers use native WebRTC/Canvas).
- See [AGENTS.md](AGENTS.md), [SECURITY.md](SECURITY.md), [CONTRIBUTING.md](CONTRIBUTING.md), and [CHANGELOG.md](CHANGELOG.md).
