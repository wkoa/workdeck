# Changelog

All notable changes to Workdeck are documented in this file.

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
