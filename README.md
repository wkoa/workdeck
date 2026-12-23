# Workdeck

A clean-room, permissively dual-licensed (**`MIT OR Apache-2.0`**) **Agent-Native open-source office suite, WebRTC meeting platform, wireless casting hub, and Android conference panel operations console**, built on [`wkoa/trestle`](https://github.com/wkoa/trestle).

Designed so **teams of any size — from a 5-person startup to a 500-person organization — can self-host an open-source Feishu / DingTalk alternative out of the box** with zero external database setup, zero copyleft lock-in, and built-in zero-trust AI governance.

---

## What Workdeck Includes Out of the Box

| Suite Pillar | Capabilities Implemented |
| --- | --- |
| **💬 Real-Time Team Messenger** | Public/Private Channels, 1:1 Direct Messages, Threaded Replies, Emoji Reactions, Safe File Attachments (SHA-256 deduplicated, XSS-safe `Content-Disposition: attachment`), `@mentions`, Online Presence & Typing Indicators via `/ws/workspace`, plus live `Workgraph` Interactive Cards |
| **📄 Collaborative Docs & Wiki** | Document Spaces, Bidirectional Markdown / Structured Block Editor (`Heading`, `Paragraph`, `Checklist`, `CodeFence`, `Callout`, `EntityEmbed`), Atomic Optimistic-Concurrency Patching, Revision History, Document Comments, and `WorkspaceGraph` Entity Backlinks |
| **✅ Tasks & Kanban Boards** | 4-column Kanban (`Backlog`, `In Progress`, `In Review`, `Done`), assignees, priority tiers, due dates, filters, and entity cross-links (`workgraph://task/<id>`) |
| **🛡️ Unified Approvals (OA + HITL)** | Multi-stage OA approval workflows (Leave / Expense / Procurement / System Access) + `Cordon` `L2HumanConsent` Ed25519 single-use technical approvals + unconditional `L3Forbidden` hard-deny, all logged to one tamper-evident SHA-256 audit chain |
| **📅 Calendar, Room Booking & WebRTC Meetings** | Team meeting scheduling, smart conference-room booking tied to `workgraph://endpoint/<panel-id>` with `409 Conflict` double-booking defense, RSVP tracking, and built-in **WebRTC Video / Audio / Screen-Share Meeting Rooms** (`/ws/meeting/{id}`) |
| **📺 Android Conference Panels & Wireless Casting** | Device Owner MDM agent (`android-agent/`), permission-free 6-digit **Wireless Cast Receiver** + browser screen/slide casting over canonical 40-byte `TPVF` binary frames, consent-first multi-touch & Android hardware remote control (`Telepane`), and Ed25519 + `versionCode` + signing-cert pinned silent APK OTA (`Weir`) |
| **🤖 AI Copilot, Living SOPs & MCP Gateway** | Built-in bilingual (EN / 中文) Copilot backed by `Cordon`'s `L0–L3` capability bus, `Waybook` executable Markdown+YAML SOPs with durable `human_gate` checkpoints, and external JSON-RPC 2.0 **MCP endpoint (`POST /api/mcp`)** for external AI agents |
| **👥 Directory, Auth & Zero-Config Persistence** | First-run Setup Wizard, PBKDF2-SHA256 passwords, HMAC-SHA256 `HttpOnly` session cookies, Department Tree, RBAC Roles (`Owner`/`Admin`/`Operator`/`Member`/`Guest`), Invite Tokens, CJK + English `Cmd/Ctrl+K` Global Search, embedded pure-Rust crash-safe persistence (`--data-dir`), and SHA-256 verified backup export |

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
| `android-agent/` | Clean-room Gradle Kotlin Android Conference Panel Agent (`org.workdeck.panelagent` `v0.3.0`, Device Owner MDM + Cast Receiver + Accessibility + MediaProjection + CI APK build) |
| `desktop-tauri/` | Real Tauri 2 native desktop application (`workdeck-desktop` `v0.3.0`, macOS/Windows/Linux installers, system tray, remote team server profiles, and local `workdeck-server` sidecar launcher) |
| `deploy/` | Turnkey Docker Compose + Caddy automatic HTTPS production deployment config |
| `.github/workflows/release.yml` | Automated 3-platform release pipeline publishing Server+Web archives, Desktop installers, Android APKs, and unified `SHA256SUMS.txt` |

---

## License & Clean-Room Guarantee

- Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
- Full-stack clean-room firewall enforced by `deny.toml` (`cargo-deny`) and `scripts/check_licenses.py`: **zero** AGPL/GPL/LGPL code, **zero** RustDesk code, **zero** GPL `x264`/FFmpeg bundles (Android uses OS `MediaCodec`; browsers use native WebRTC/Canvas).
- See [AGENTS.md](AGENTS.md), [SECURITY.md](SECURITY.md), and [CONTRIBUTING.md](CONTRIBUTING.md).
