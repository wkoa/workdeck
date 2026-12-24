# Workdeck

A clean-room, permissively dual-licensed (**`MIT OR Apache-2.0`**) **Agent-Native open-source office suite, WebRTC meeting platform, wireless casting hub, and Android conference panel operations console**, built on [`wkoa/trestle`](https://github.com/wkoa/trestle).

Designed so **teams of any size — from a 5-person startup to a 500-person organization — can self-host an open-source Feishu / DingTalk alternative out of the box** with zero external database setup, zero copyleft lock-in, and built-in zero-trust AI governance.

---

## Local assistant pilot

[Declare versioned owner goals and inspect explicit dates (V4)](docs/AGENT-NATIVE-V4-GOALS-DATES.md): accountable declarations and internal signoff observations, not execution authority or scheduling.

[Preview source withdrawal impact (V4)](docs/AGENT-NATIVE-V4-SOURCE-IMPACT.md): metadata only, with no current-source authorization where trusted watermark is missing.

[Compare recorded observations and preview governed improvements (V4)](docs/AGENT-NATIVE-V4-EVIDENCE-PREVIEWS.md): no activation, billing, or claim of causal savings.

[Preview private intent and reconcile a frozen work inventory (V4)](docs/AGENT-NATIVE-V4-EXPECTATIONS.md). Missing time or authority remains unresolved; omitted registered work is visible even if not selected for a round.

[Try the governed OPC-001 round (V4 pilot)](docs/AGENT-NATIVE-V4-GOVERNED-ROUND.md): approve a frozen internal goal and its budget, compare every expected source with the actual draft, and record human acceptance separately from execution.

[Run an OPC-001 operating round (V3.2)](docs/AGENT-NATIVE-V32.md). Choose up to five internal assignments, cap execution attempts, review evidence and carry unfinished work into the next round. Milestone status never grants authority.

[Try the V3.1 local inbox and self-operation workflow](docs/AGENT-NATIVE-V31.md).
Save first, optionally ask a single-owner loopback inference service for a suggestion, and review a correction on independent examples before enabling it. The inbox works without a model. The personal offline switch does not isolate other office integrations.

## Personal workspace pilot

Open [Today](http://127.0.0.1:8787/#today) after starting a local demo.
Try a source-linked release draft, return it for revision, compare a project
rule against a holdout, and explicitly approve or roll it back. This branch
pins a companion Trestle revision. Before it is published, use a sibling
`Trestle` checkout and run
`python3 scripts/cargo_sibling.py run --locked -p workdeck-server -- --demo`.

Read the [developer and pilot guide](docs/AGENT-NATIVE-V2.md) before
upgrading a data directory. Historical snapshots with no inventory section
are reported as unverified. Persistent operations writes remain disabled.

## What Workdeck Includes Out of the Box

| Suite Pillar | Capabilities Implemented |
| --- | --- |
| **💬 Real-Time Team Messenger** | Public/Private Channels, 1:1 Direct Messages, Threaded Replies, Emoji Reactions, **Read Receipts** (`message_read`), **64 MiB Streaming File Attachments** + HTTP `Range` `206` downloads, Cursor Pagination, `@mentions`, Online Presence & Typing Indicators via `/ws/workspace`, live `Workgraph` Interactive Cards, plus **Feishu / DingTalk-Compatible Incoming & Signed Outgoing Webhook Bots** |
| **✉️ Enterprise Mail & Shared Team Drive** | Built-in Webmail (`Inbox`/`Sent`/`Drafts`/`Starred`/`Archive`/`Trash`), pure-Rust async **SMTP (`STARTTLS`/`SMTPS`)**, RFC 5545 `.ics` meeting invites, one-click **Mail → Kanban Task** & **Mail → Forward to Channel**, plus **Shared Team Drive** (`Company`/`Department`/`Personal` folders backed by 64 MiB streaming deduplicated blobs) |
| **📄 Collaborative Docs & Wiki** | Document Spaces, Bidirectional Markdown / Structured Block Editor (`Heading`, `Paragraph`, `Checklist`, `CodeFence`, `Callout`, `EntityEmbed`), Atomic Optimistic-Concurrency Patching, Revision History, Document Comments, and `WorkspaceGraph` Entity Backlinks |
| **✅ Tasks & Kanban Boards** | 4-column Kanban (`Backlog`, `In Progress`, `In Review`, `Done`), assignees, priority tiers, due dates, filters, and entity cross-links (`workgraph://task/<id>`) |
| **🛡️ Unified Approvals (OA + HITL)** | Multi-stage OA approval workflows (Leave / Expense / Procurement / System Access) + `Cordon` `L2HumanConsent` Ed25519 single-use technical approvals + unconditional `L3Forbidden` hard-deny, all logged to one tamper-evident SHA-256 audit chain |
| **📅 Calendar, Room Booking & WebRTC Meetings** | Team meeting scheduling, smart conference-room booking tied to `workgraph://endpoint/<panel-id>` with `409 Conflict` double-booking defense, RSVP tracking, and built-in **WebRTC Video / Audio / Screen-Share Meeting Rooms** (`/ws/meeting/{id}`) |
| **📺 Android Conference Panels & Wireless Casting** | Device Owner MDM agent (`android-agent/`), one-tap `workdeck-panel-provision-v1` JSON/QR provisioning, permission-free 6-digit **Wireless Cast Receiver** + browser screen/slide casting over canonical 40-byte `TPVF` binary frames (JPEG + H.264 Annex-B `MediaCodec` pipeline), consent-first multi-touch & Android hardware remote control (`Telepane`), and Ed25519 + `versionCode` + signing-cert pinned silent APK OTA (`Weir`) |
| **🤖 AI Copilot, Living SOPs & MCP Gateway** | Built-in bilingual (EN / 中文) Copilot + **Pluggable OpenAI-Compatible / Ollama / vLLM LLM Backend** strictly gated by `Cordon`'s `L0–L3` capability bus (`L2` Ed25519 approval cards, `L3` never exposed to models), `Waybook` executable Markdown+YAML SOPs with durable `human_gate` checkpoints, and external JSON-RPC 2.0 **MCP endpoint (`POST /api/mcp`)** |
| **🖥️ In-App Server, Domain & Mail Agent Ops** | Configure **Managed Servers**, **Managed Domains** (`A`/`MX`/`SPF`/`DKIM`/`DMARC` auto-generation + Cloudflare/Webhook DNS push), and **Mail Servers** (External SMTP or `--profile mail` **MIT Mox**) directly inside Workdeck; AI Copilot & `Waybook` Living SOPs (`infra-domain-mail-setup`, `infra-mail-dkim-rotation`) autonomously audit DNS, probe servers, reconcile records, and rotate DKIM keys strictly behind `Cordon` `L2HumanConsent` Ed25519 approval (`infra.domain.delete_zone` hard-denied at `L3Forbidden`) |
| **👥 Directory, Self-Registration, 2FA/SSO & Zero-Config Persistence** | First-run Setup Wizard, **Invite-Only / Domain-Allowlist / Open Self-Registration with 6-Digit Email Verification Codes**, **Password Reset & Change**, PBKDF2-SHA256 passwords, **RFC 6238 TOTP 2FA + Recovery Codes**, **Enterprise OIDC SSO (PKCE `S256`)**, Department Tree, RBAC Roles, CJK + English `Cmd/Ctrl+K` Global Search, embedded crash-safe persistence (`--data-dir`) with WAL compaction, SHA-256 verified backup export/restore, and Prometheus `/metrics` |

---

## Quick Start

### 1. Instant Local Demo (`--demo`, 30 Seconds)
```bash
cargo run -p workdeck-server -- --demo --bind 127.0.0.1:8787
```
Open `http://127.0.0.1:8787` — includes pre-seeded channels, docs, Kanban tasks, multi-stage OA approvals, room bookings, simulated Android panel (`panel-room-301`), Bilingual UI (`中文` / `English`), and instant Demo Persona Switcher (`Alice · Admin`, `Bob · Member`, `Carol · IT Ops`).

### 2. Persistent Team Deployment (Zero External DB)
```bash
cargo run --release -p workdeck-server -- --bind 127.0.0.1:8787 --web-dir ./web --data-dir ./workdeck-data
```
Complete the first-run Setup Wizard to create your organization & Owner account, then generate invite codes for your team.

### 3. Production HTTPS + WSS (Docker + Caddy Auto-TLS)
```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml up -d --build
```
See [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md), [android-agent/README.md](android-agent/README.md), and [desktop-tauri/README.md](desktop-tauri/README.md).

---

## Repository Layout

| Path | Role |
| --- | --- |
| `crates/workdeck-storage` | Pure-Rust crash-safe atomic snapshot & WAL store, PBKDF2-SHA256 passwords, HMAC-SHA256 sessions, safe blob store, CJK+EN full-text search (`unsafe_code = "forbid"`) |
| `crates/workdeck-core` | Office collaboration engine (Org/RBAC, Messenger, Docs, Kanban, Multi-Stage OA Approvals, Calendar, Copilot) + Conference Panel Actions, Waybook SOPs, Weir OTA (`unsafe_code = "forbid"`) |
| `crates/workdeck-server` | Self-hostable `axum` HTTP + WebSocket server (`/ws/workspace`, `/ws/meeting/{id}`, `/ws/agent/{id}`, `/ws/console/{id}`, `/api/mcp`) with per-request CSP nonces and CSWSH Origin protection |
| `crates/workdeck-android-core` | Pure-Rust (`rlib` + `cdylib`, `unsafe_code = "forbid"`) Android Agent core ready for `cargo-ndk` |
| `web/` | Zero-build bilingual (`中文` / `English`) PWA Web Workspace & Operations Console (also compiled into `workdeck-server` for single-binary runs; vanilla HTML/CSS/ES modules, mobile drawer, Kanban DnD, WebRTC meeting room, zero `innerHTML`) |
| `android-agent/` | Clean-room Gradle Kotlin Android Conference Panel Agent (`org.workdeck.panelagent` `v0.5.0`, Device Owner MDM + QR Provisioning + Cast Receiver H.264/JPEG + Accessibility + MediaProjection + CI APK build) |
| `desktop-tauri/` | Real Tauri 2 native desktop application (`workdeck-desktop` `v0.5.0`, macOS/Windows/Linux installers, system tray, LAN Drop, remote team server profiles, and local `workdeck-server` sidecar launcher) |
| `deploy/` | Turnkey Docker Compose + Caddy automatic HTTPS production deployment config |
| `.github/workflows/release.yml` | Automated 3-platform release pipeline publishing Server+Web archives, Desktop installers, Android APKs, and unified `SHA256SUMS.txt` |

---

## License & Clean-Room Guarantee

- Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
- Full-stack clean-room firewall enforced by `deny.toml` (`cargo-deny`) and `scripts/check_licenses.py`: **zero** AGPL/GPL/LGPL code, **zero** RustDesk code, **zero** GPL `x264`/FFmpeg bundles (Android uses OS `MediaCodec`; browsers use native WebRTC/Canvas).
- See [AGENTS.md](AGENTS.md), [SECURITY.md](SECURITY.md), and [CONTRIBUTING.md](CONTRIBUTING.md).
