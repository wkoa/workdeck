# Workdeck `1.0.0` GA — HTTP & WebSocket API Reference

This document provides a concise, operator- and integrator-oriented reference for Workdeck `1.0.0` GA's REST and WebSocket endpoints. For a live machine-readable contract (schemas, methods, and parameters), fetch **`GET /api/openapi.json`** directly from a running `workdeck-server`.

---

## General Conventions & Security

- **Base URL**: `http://127.0.0.1:8787` (local) or `https://workdeck.example.com` (production TLS).
- **Session Authentication**: Authenticated browser and API calls use the signed HMAC-SHA256 `HttpOnly; SameSite=Lax` session cookie (`Secure` when behind HTTPS / `X-Forwarded-Proto: https`).
- **RBAC & `Cordon` Risk Tiers**:
  - `L0ReadOnly`: read-only queries, diagnostics, and previews.
  - `L1ReversibleDraft`: reversible collaboration writes or staged drafts.
  - `L2HumanConsent`: sensitive technical, infrastructure, or personal governance actions requiring explicit Ed25519-signed human confirmation (`202 Accepted` with a consent ticket until approved).
  - `L3Forbidden`: unconditionally hard-denied actions (e.g., `panel.factory.reset`, `infra.domain.delete_zone`); never exposed to AI Copilot or MCP `tools/list`.
- **Rate Limiting & Browser Isolation**:
  - Auth endpoints enforce a bounded sliding-window rate limiter returning `429 Too Many Requests` + `Retry-After`.
  - HTML responses include per-request 128-bit CSP nonces; responses set `Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Resource-Policy: same-origin`, `X-Content-Type-Options: nosniff`, and `X-Frame-Options: DENY`.
  - WebSocket endpoints enforce CSWSH `Origin` allowlisting (`--allowed-origin`).
  - Personal & OPC V4 endpoints always return `Cache-Control: private, no-store` and never project into MCP or organization-wide channels.
- **Outbound SSRF & Secret Hygiene Hardening**:
  - Remote model discovery and outbound provider requests validate resolved IPs against loopback/private/link-local/unspecified blocks and **pin the verified IP at connect time** to neutralize DNS rebinding attacks.
  - Stored provider API keys are **origin-bound** to `(provider_mode, scheme, host, port)` and are automatically cleared whenever the provider mode or endpoint origin changes without supplying a replacement key.
  - Settings patch endpoints apply **non-destructive partial updates** so omitted fields and same-origin stored secrets remain intact.
  - Portable workspace backup exports (`GET /api/admin/backup`) automatically strip plaintext integration and provider secrets via `redacted_for_backup()`.

---

## 1. Discovery, Health & PWA Assets

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/health` | Public | Liveness and readiness probe (`200 OK`). |
| `GET /api/version` | Public | Returns server version (`1.0.0`), active web asset source (`disk` / `embedded`), and runtime diagnostics. |
| `GET /api/openapi.json` | Public | Serves the machine-readable **OpenAPI 3.1** specification for Workdeck's REST API surface. |
| `GET /metrics` | Monitoring | Exposes Prometheus text-format runtime, WebSocket, and storage metrics. |
| `GET /sw.js` | Public | Serves the installable PWA Service Worker script (also paired with `GET /manifest.webmanifest` and `GET /icon.svg`). |

---

## 2. Authentication, 2FA, OIDC & Registration

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/auth/status` | Public / Session | Returns initialization state, active session user (if signed in), registration policy, OIDC SSO status, and demo mode flag. |
| `POST /api/auth/setup` | Uninitialized Only | Completes the First-Run Setup Wizard, creating the organization and initial `Owner` account (PBKDF2-SHA256). |
| `POST /api/auth/login` | Public (Rate-Limited) | Authenticates email + password (plus TOTP/recovery code when 2FA is enabled) and sets the signed `HttpOnly` session cookie. |
| `POST /api/auth/logout` | Session | Revokes the server-side HMAC session token immediately, clears the session cookie, and sends **`Clear-Site-Data: "cookies", "storage"`** so shared browsers retain zero cached credentials or workspace state. |
| `POST /api/auth/register/request-code` | Public (Rate-Limited) | Sends a time-limited 6-digit email verification code under the active `RegistrationPolicyConfig` (`InviteOnly` / `DomainAllowlist` / `Open`). |
| `POST /api/auth/register` | Public (Rate-Limited) | Registers a new member account using an invite token, domain-allowlist verification code, or open signup policy. |
| `POST /api/auth/password/request-reset` | Public (Rate-Limited) | Issues a time-limited password reset code over the configured mail transport. |
| `POST /api/auth/password/reset` | Public (Rate-Limited) | Verifies the reset code, updates the password hash, and immediately revokes all active sessions for the account. |
| `POST /api/auth/password/change` | Session | Changes the authenticated user's password after verifying the current password. |
| `POST /api/auth/totp/setup` | Session | Generates a new RFC 6238 TOTP secret (`otpauth://` URI) and single-use recovery codes. |
| `POST /api/auth/totp/enable` | Session | Verifies a TOTP code (±1 step clock skew) and activates 2FA on the account. |
| `POST /api/auth/totp/disable` | Session | Disables 2FA after re-verifying credentials/code. |
| `GET /api/auth/oidc/start` | Public | Initiates Enterprise OIDC SSO flow with RFC 7636 PKCE (`S256`) and CSRF `state`/`nonce` cookie binding. |
| `GET /api/auth/oidc/callback` | Public | Completes OIDC token exchange, links/auto-provisions the user, maps `admin_groups`, and issues a session cookie. |
| `POST /api/auth/demo-switch` | Demo Mode Only | Switches between seeded demo personas (`Alice · Admin`, `Bob · Member`, `Carol · IT Ops`) when started with `--demo`. |

---

## 3. Team Collaboration

### Workspace Overview, Search & Organization Directory

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/workspace/summary` | Session | Workspace overview counts, modules, and active user context. |
| `GET /api/notifications` | Session | Returns the authenticated owner's unified `NotificationFeed` (`Cache-Control: private, no-store`; `total_unread`, per-category `counts` for `approvals`, `reminders`, `agent_consents`, `unread_mail`, `mentions`, and up to 50 newest-first `items`). Enforces strict owner & channel-membership isolation and never implicitly marks items read or approved. |
| `GET /api/search` | Session | CJK + English full-text global search (`?q=`) across channels, messages, mail, drive, docs, tasks, and approvals. |
| `GET /api/graph/backlinks` | Session | Queries `WorkspaceGraph` entity cross-references (`workgraph://...`). |
| `GET /api/org/departments` · `POST /api/org/departments` | Session / Admin | Lists or creates organizational departments. |
| `GET /api/org/members` | Session | Lists workspace directory members and roles. |
| `PATCH /api/org/members/{id}/role` | Admin / Owner | Updates a member's RBAC role. |
| `PATCH /api/org/members/{id}/active` | Admin / Owner | Activates or suspends a member account. |
| `GET /api/org/invites` · `POST /api/org/invites` | Admin / Owner | Lists or generates invite tokens for team onboarding. |

### Messenger & Webhook Bots

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/channels` · `POST /api/channels` | Session | Lists visible channels or creates a public/private channel. |
| `POST /api/channels/dm` | Session | Creates or opens a 1:1 direct message channel. |
| `PATCH /api/channels/{id}` | Session | Renames a channel or updates its topic (broadcast over `/ws/workspace`). |
| `GET /api/messages` · `POST /api/messages` | Session | Fetches channel messages with cursor pagination (`?channel_id=&before=&limit=`) or posts a message/thread reply/card. |
| `GET /api/messages/{id}/replies` | Session | Lists threaded replies under a parent message. |
| `POST /api/messages/{id}/reactions` | Session | Toggles an emoji reaction on a message. |
| `POST /api/messages/{id}/read` | Session | Records a per-message read receipt and broadcasts `message_read` over `/ws/workspace`. |
| `PATCH /api/messages/{id}` · `DELETE /api/messages/{id}` | Session | Edits or soft-deletes a message. |
| `GET /api/webhooks/incoming` · `POST /api/webhooks/incoming` · `DELETE /api/webhooks/incoming/{id}` | Admin / Owner | Manages Workdeck / Feishu / DingTalk-compatible incoming bot webhooks. |
| `POST /api/hooks/in/{token}` | Token (+ Optional HMAC) | External incoming webhook bot delivery into a target channel. |
| `GET /api/webhooks/outgoing` · `POST /api/webhooks/outgoing` · `DELETE /api/webhooks/outgoing/{id}` | Admin / Owner | Manages SSRF-hardened signed outgoing webhooks (`X-Workdeck-Signature-256`). |
| `POST /api/webhooks/outgoing/{id}/test` | Admin / Owner | Sends a signed test ping and records delivery status. |

### Enterprise Mail (Webmail, SMTP & Inbound Webhook)

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/mail` | Session | Lists mailbox messages by folder (`inbox`, `sent`, `drafts`, `starred`, `archive`, `trash`). |
| `POST /api/mail/send` | Session | Sends workspace-internal mail and/or dispatches external recipients via async SMTP (`STARTTLS`/`SMTPS`). |
| `POST /api/mail/drafts` | Session | Saves or updates a mail draft. |
| `PATCH /api/mail/{id}` · `DELETE /api/mail/{id}` | Session | Updates read/starred/folder flags or deletes a mail message. |
| `POST /api/mail/{id}/to-task` | Session | Converts an email into a linked Kanban task (`workgraph://mail/<id>`). |
| `POST /api/mail/{id}/forward-channel` | Session | Forwards an email summary into a Messenger channel. |
| `POST /api/mail/inbound` | Inbound Token or HMAC-SHA256 | **Inbound Enterprise Mail Webhook**: authenticates via constant-time `X-Workdeck-Inbound-Token` or HMAC-SHA256 body signature, validates strict bounds (1 MiB body, 998-byte subject, 100 recipients, 32 attachments, no CRLF/NUL), deduplicates per recipient by RFC 5322 `message_id`, links threads via `in_reply_to`, delivers into active local mailboxes, audits into the SHA-256 chain, and pushes real-time notifications over `/ws/workspace`. |

### Shared Team Drive & Safe Content-Addressed Blobs

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/drive/folders` · `POST /api/drive/folders` | Session | Lists or creates `Company`, `Department`, or `Personal` shared Drive folders. |
| `PATCH /api/drive/folders/{id}` | Session | Renames a Drive folder (`{ "name": string }`, `1..=120` printable chars), enforcing active member/owner permissions and recording a Cordon audit entry. |
| `DELETE /api/drive/folders/{id}` | Session | Deletes an empty or permitted Drive folder. |
| `GET /api/drive/files` · `POST /api/drive/files` | Session | Lists Drive files or registers an uploaded blob in a Drive folder. |
| `PATCH /api/drive/files/{id}` · `DELETE /api/drive/files/{id}` | Session | Moves/renames or removes a Drive file entry. |
| `POST /api/files` | Session | Uploads a JSON-encoded file attachment into the content-addressed blob store. |
| `POST /api/files/stream` | Session | Streams raw binary uploads up to **64 MiB** with incremental SHA-256 deduplication. |
| `GET /api/files/{blob_id}` | Session | Downloads a blob with RFC 9110 `Range` / `206 Partial Content` support and forced `Content-Disposition: attachment` for active MIME types. |

### Collaborative Docs & Wiki

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/docs/spaces` · `POST /api/docs/spaces` | Session | Lists or creates documentation spaces. |
| `GET /api/docs` | Session | Lists documents across spaces. |
| `POST /api/docs/import-markdown` | Session | Imports a Markdown document into structured Workdeck blocks. |
| `GET /api/docs/{id}` | Session | Reads a document's structured blocks, metadata, and revision number. |
| `GET /api/docs/{id}/export` | Session | Exports a document as Markdown (`Content-Type: text/markdown; charset=utf-8`, sanitized ASCII fallback + RFC 5987 `filename*` `Content-Disposition: attachment`, `X-Content-Type-Options: nosniff`, `Cache-Control: private, no-store`). |
| `POST /api/docs/{id}/patch` | Session | Applies atomic optimistic-concurrency block edits (`Heading`, `Paragraph`, `Checklist`, `CodeFence`, `Callout`, `EntityEmbed`). |
| `GET /api/docs/{id}/comments` · `POST /api/docs/{id}/comments` | Session | Lists or adds document review comments. |
| `GET /api/docs/{id}/history` | Session | Retrieves document revision history. |

### Kanban Tasks

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/tasks` · `POST /api/tasks` | Session | Lists tasks (filterable by status/assignee/priority) or creates a Kanban task. |
| `PATCH /api/tasks/{id}` · `DELETE /api/tasks/{id}` | Session | Updates column (`Backlog`, `In Progress`, `In Review`, `Done`), assignee, due date, priority, links, or deletes a task. |

### Unified Approvals (Multi-Stage OA + `Cordon` L2 HITL)

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/approvals/templates` | Session | Lists multi-stage OA approval templates (Leave, Expense, Procurement, System Access). |
| `GET /api/approvals` · `POST /api/approvals` | Session | Lists OA requests or submits a new multi-stage approval workflow. |
| `POST /api/approvals/{id}/decide` | Approver | Records a stage approval or rejection (chained into the SHA-256 audit log). |
| `POST /api/approvals/{id}/cancel` | Requester / Admin | Cancels an in-flight OA approval request. |
| `GET /api/consents` | Session | Lists pending `Cordon` `L2HumanConsent` Ed25519 HITL approval tickets. |
| `POST /api/consents/{request_id}/resolve` | Approver | Approves (issuing a single-use Ed25519 consent token) or rejects a pending `L2` technical action. |

### Calendar, Smart Room Booking & `.ics` Invites

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/calendar/events` · `POST /api/calendar/events` | Session | Lists or schedules meetings with optional conference-room panel booking (`409 Conflict` double-booking defense) and email `.ics` invites. |
| `PATCH /api/calendar/events/{id}` · `DELETE /api/calendar/events/{id}` | Session | Reschedules (re-checking room conflicts) or cancels an event. |
| `POST /api/calendar/events/{id}/rsvp` | Session | Records attendee RSVP (`accepted` / `tentative` / `declined`). |
| `GET /api/calendar/events/{id}/ics` | Session | Exports an RFC 5545 `.ics` calendar invitation. |
| `GET /api/calendar/export.ics` | Session | Exports all accessible workspace calendar events as a batch RFC 5545 `.ics` calendar (`text/calendar; charset=utf-8`, CRLF line endings, escaped fields, `Content-Disposition: attachment; filename="workdeck-calendar.ics"`, `X-Content-Type-Options: nosniff`, `Cache-Control: private, no-store`). |

---

## 4. Real-Time WebSockets, Conference Panels & LAN Drop

### WebSocket Endpoints (CSWSH `Origin`-Checked)

| Endpoint | Auth | Purpose |
| --- | --- | --- |
| `GET /ws/workspace` | Session Cookie | Real-time workspace bus: messages, edits/deletes, read receipts (`message_read`), reactions, typing indicators, online presence, channel updates, inbound mail notifications, and OA/HITL approval alerts. |
| `GET /ws/meeting/{meeting_id}` | Session Cookie | Multi-party **WebRTC** signaling relay (SDP offer/answer, ICE candidates, audio/video/screen-share mute state, room join/leave). |
| `GET /ws/agent/{panel_id}` | First-Frame `agent_hello` | Android Conference Panel Agent (`org.workdeck.panelagent`) persistent control plane + 40-byte big-endian `TPVF` binary video frames (H.264/VP8/JPEG, max 512 KiB). Zero tokens in URL query strings. |
| `GET /ws/console/{panel_id}` | Session Cookie | Operator browser/desktop console stream for wireless screen/slide casting and consent-first `Telepane` touch/hardware remote control. |

### Conference Panel, OTA & LAN Drop REST Endpoints

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/panels` | Session | Lists connected/registered Android conference panels, health telemetry, and `connection_degraded` / reconnect watchdog counters. |
| `POST /api/panels/provisioning-bundle` | Admin / IT Ops | Generates a `workdeck-panel-provision-v1` JSON/QR provisioning bundle (with optional Ed25519 OTA public key and signing-cert SHA-256 pin). |
| `GET /api/actions` | Session | Lists registered `Cordon` capability descriptors and risk tiers (`L3Forbidden` excluded from agent views). |
| `POST /api/panels/{id}/invoke` | Session (`Cordon`) | Invokes a panel action (`L0` health inspect, `L2` reboot/OTA/cache clear/app restart → returns `202 Accepted` consent ticket). |
| `GET /api/ota/demo-manifest` · `POST /api/ota/verify` | Session / IT Ops | Inspects a sample manifest or verifies a signed `Weir` Ed25519 OTA manifest (monotonic `versionCode`, signing-cert pin, SHA-256 digest). |
| `GET /api/lan-drop/info` · `POST /api/lan-drop/peers` | Session | `Ferry` LocalSend v2 compatible LAN Drop discovery hub metadata and peer registration. |

---

## 5. AI Copilot, Living SOPs, Infrastructure Ops & MCP

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/copilot/status` | Session | Reports active Copilot engine (deterministic bilingual engine vs. pluggable OpenAI-compatible / Ollama / vLLM backend). |
| `POST /api/copilot/chat` | Session (`Cordon`) | Sends a bilingual (EN / 中文) Copilot turn; any tool call executes strictly through `Cordon` `L0–L2` (`L2` emits Ed25519 approval cards; `L3` never exposed). |
| `POST /api/mcp` | Session (`Cordon`) | External JSON-RPC 2.0 **Model Context Protocol (MCP)** gateway inheriting `principal ∩ agent` RBAC scopes (`L3Forbidden` actions omitted from `tools/list` and hard-denied). |
| `GET /api/sops` | Session | Lists executable `Waybook` Markdown+YAML Living SOPs (including `infra-domain-mail-setup`, `infra-mail-dkim-rotation`, panel triage, and OTA). |
| `POST /api/sops/run` · `POST /api/panels/{id}/sop/run` | Session | Starts a global or panel-scoped `Waybook` SOP run (pausing cleanly at durable `human_gate` checkpoints). |
| `GET /api/sop/pending` · `POST /api/sop/runs/{run_id}/resume` | Session / Approver | Lists paused SOP runs awaiting human gate review and resumes or aborts a run. |
| `GET /api/infra/domains` · `POST /api/infra/domains` · `DELETE /api/infra/domains/{id}` | Admin / Owner | Manages corporate domains (`A`/`MX`/`SPF`/`DKIM`/`DMARC` auto-generation and DNS provider settings). |
| `POST /api/infra/domains/{id}/audit` | Admin / Owner (`L0`) | Audits live DNS health (0–100 score across `MX`, `SPF`, `DKIM`, `DMARC`). |
| `POST /api/infra/domains/{id}/apply-dns` | Admin / Owner (`L2`) | Reconciles drifted/missing DNS records via Cloudflare or signed webhook behind an Ed25519 approval card. |
| `POST /api/infra/domains/{id}/rotate-dkim` | Admin / Owner (`L2`) | Orchestrates staged DKIM key rotation behind an Ed25519 approval card. |
| `GET /api/infra/servers` · `POST /api/infra/servers` · `DELETE /api/infra/servers/{id}` | Admin / Owner | Registers or removes managed application/mail hosts. |
| `POST /api/infra/servers/{id}/probe` | Admin / Owner (`L0`) | Runs live TCP/TLS/HTTP reachability probes on a managed server. |
| `POST /api/infra/servers/{id}/restart-service` | Admin / Owner (`L2`) | Triggers a signed remote service restart webhook behind an Ed25519 approval card. |
| `POST /api/infra/invoke` | Admin / Owner (`Cordon`) | Invokes any `infra.*` `Cordon` action (`infra.domain.delete_zone` is hard-denied at `L3Forbidden`). |
| `GET /api/ops/overview` · `POST /api/ops/bom/import-csv` · `POST /api/ops/bom/plan-shortages` · `POST /api/ops/stock/receive` · `POST /api/ops/ledger/entries` · `GET /api/ops/projects/{project_id}/pnl` | Session | OPC Hardware & Algorithm Operations powered by `Tallier` (CSV BOM import, MRP shortage planning, stock receipts, double-entry ledger, and project P&L). |

---

## 6. Personal & OPC Agent-Native Workspace (V2–Stage 5) & Unified Settings

All `/api/personal*` and `/api/settings*` endpoints are **principal-local** (never accessible to external agents/MCP), require an authenticated user session, and return `Cache-Control: private, no-store`. `L2HumanConsent` mutations return `202 Accepted` with a consent prompt that must be confirmed via `POST /api/personal/confirm`. See **[V4.0 Governance Charter](GOVERNANCE-CHARTER-V4.md)** for goal, verification, unknown-cost, and self-recorded ledger invariants.

### Unified Settings Center (`#settings`) & Multi-Provider Model Configuration

| Method & Path | Auth / Risk | Purpose |
| --- | --- | --- |
| `GET /api/settings` | Session (`L0`) | Fetches unified personal UI preferences (`onboarding_completed`, `default_currency`, `default_language`, `landing_view`, `desktop_notifications`, `briefing_hour_local`), secret-redacted personal model config (`PublicOmlxConfigView`), resolved `effective_model`, `org_defaults`, `is_admin`, `can_override_model`, `demo`, and `authority_anchor` status (including `path` for Admin/Owner). |
| `POST /api/settings/personal` | Session `office:write` (`L1`) | Atomically pre-validates and applies **non-destructive partial updates** to personal `preferences` and/or personal assistant `model` (`OmlxConfigUpdate`: local loopback `oMLX`, OpenAI-compatible multi-provider endpoint + API key, or `company_default` inheritance; `temperature`/`max_tokens` default to following `oMLX` server defaults unless explicitly overridden). Stored `api_key` values are **origin-bound** to `(provider_mode, scheme, host, port)` and cleared automatically if provider mode or origin changes without an explicit new key. Returns `403 Forbidden` if non-admin personal model override is disabled by org policy; responses never echo raw API keys. |
| `POST /api/settings/org-defaults` | Admin / Owner (`L1`) | Applies **non-destructive partial updates** to organization-wide UI defaults, `allow_personal_model_override` policy, and shared company default AI model (`default_model`; rejects recursive `provider_mode: "company_default"` and clears stored company `api_key` automatically on provider/origin change). Returns redacted `org_defaults` (`PublicOrgDefaultsView`) and resolved `effective_model`. |
| `POST /api/personal/omlx/discover` | Session `office:read` (`L0`) | Probes `/models` or `/v1/models` for `scope: "personal" | "company_default" | "org_defaults"` (Admin/Owner required for `org_defaults`) across local loopback `oMLX`, OpenAI-compatible providers (with optional inline or same-origin stored API key), or saved company defaults, enforcing strict loopback/SSRF validation with **connect-time DNS IP pinning**. Returns `OmlxDiscoveryResult`. |
| `POST /api/personal/omlx/config` | Session `office:write` (`L1`) | Validates and applies a **non-destructive partial update** to owner-local assistant model configuration (`OmlxConfigUpdate`: `provider_mode`, `base_url`, `model`, `settings_path`, origin-bound API key preservation/update/clear, and optional inference parameter overrides that otherwise follow `oMLX` defaults). Enforces org override policy (`403`) and returns secret-free `PublicOmlxConfigView`. |

### Multi-Turn Streaming Agent Thread Runtime (SSE, `Cordon L0ReadOnly` Tools & Hash-Chained Receipts)

The owner-local Agent Thread runtime provides stateful multi-turn execution with server-sent streaming (`text/event-stream`), hard turn/tool-call ceilings (`max_turns` in `1..=100`, default `24`; `max_tool_calls` in `1..=120`, default `24`), iterative `Cordon L0ReadOnly` workspace inspection, inline `L1/L2` consent suspension (`awaiting_consent`), optional `G0–G5` goal + `--authority-dir` anti-rollback checks, and tamper-evident SHA-256 hash-chained evidence receipts (`ThreadReceiptBundle`). Unmeasured local power/hardware or unbilled external costs always remain `unknown`, and engineering run receipts never constitute Track B human/commercial sign-off.

| Method & Path | Auth / Risk | Purpose |
| --- | --- | --- |
| `GET /api/personal/agent/threads` | Session (`L0`) | Lists the signed-in owner's retained agent threads (up to 60 per owner) as `AgentThreadSummary` items (`id`, `title`, `goal_key`, `status`, `budget`, `event_count`, `event_head`, `chain_valid`, `pending_consent_count`, timestamps). |
| `POST /api/personal/agent/threads` | Session (`L1`, `201`) | Creates a new owner-local `AgentThread` (`ath-<uuid>`) with a title (`1..=200` printable chars), optional `G0–G5` `goal_key` binding (`LocalGoalKey`), and optional `budget` ceilings (`max_turns`, `max_tool_calls`), initialized at `"genesis"` `event_head`. |
| `GET /api/personal/agent/threads/{id}` | Session (`L0`) | Loads the full owner-local `AgentThread`, including its append-only SHA-256 hash-chained `events` log (up to 400 events), `chain_valid` verification status, budget usage, and pending `L1/L2` consent challenges. |
| `PATCH /api/personal/agent/threads/{id}` | Session (`L1`) | Updates thread metadata (`{ "title"?: string, "status"?: "active" \| "completed" \| "halted" }`; printable title `1..=200` chars). Serialized via per-thread concurrency lock (`409 Conflict` if a turn is running or if leaving `awaiting_consent` while unresolved pending consents exist), audited as `personal.agent.thread.update`, and returns `{ "thread": AgentThread }`. |
| `DELETE /api/personal/agent/threads/{id}` | Session (`L1`) | Deletes an owner-local `AgentThread` (`{ "deleted": true, "thread_id": "<id>" }`), serialized via per-thread concurrency lock (`409 Conflict` if busy or if unresolved pending `L1/L2` consents exist; `404` if absent or owned by another principal) and audited as `personal.agent.thread.delete`. |
| `POST /api/personal/agent/threads/{id}/turns` | Session (`L1` / SSE) | Executes a multi-turn assistant turn and streams **`text/event-stream`** SSE events (`Cache-Control: private, no-store`) with deterministic offline fallback when no inference server is reachable. Verifies any bound `G0–G5` goal against `--authority-dir` (fail-closed on withdrawal or rollback), enforces hard turn/tool budgets, iteratively runs `L0ReadOnly` tools, and suspends into `awaiting_consent` when an `L1/L2` action is proposed. SSE event types: `turn_start`, `goal_check`, `tool_call`, `tool_result`, `delta`, `consent_required`, `turn_end`, `error`. |
| `POST /api/personal/agent/threads/{id}/actions/{action_id}/decision` | Session (`L1` / `L2`) | Approves or rejects a suspended inline `L1/L2` `ConsentChallenge` bound to `action_id`. Before executing an approved mutation, re-verifies any bound `G0–G5` goal and detached `--authority-dir` anti-rollback anchor (fail-closed if withdrawn or rolled back), records the decision and audited `receipt_ref` in the thread's SHA-256 chain, and resumes thread state. |
| `GET /api/personal/agent/threads/{id}/receipt` | Session (`L0`) | Exports a self-contained **`ThreadReceiptBundle`** (`schema_version: 1`) containing the full SHA-256 hash-chained `events`, `event_head`, `chain_valid`, paired `tool_io_manifest` (`args_digest` + `result_digest`), detached `--authority-dir` status/head, and V4.0 Charter honesty notices (`cost_honesty_notice`, `ledger_honesty_notice`, `human_signoff_status`). |
| `POST /api/personal/agent/threads/{id}/replay` | Session (`L0`) | Runs a deterministic, zero-side-effect read-only verification replay (**`ThreadReplayReport`**) recomputing every SHA-256 link from `"genesis"` to `event_head`, validating goal bindings, and summarizing `verified_events`, `first_invalid_seq`, `l0_tool_calls`, `l1_l2_challenges`, `approved_actions`, and `rejected_actions` without invoking any external model or mutating state. |
| `GET /api/personal/pilot/evidence-pack` | Session (`L0`) | Exports a secret-free **`PilotEvidencePack`** JSON (`Cache-Control: private, no-store`; pass `?download=1` to set `Content-Disposition: attachment; filename="workdeck-pilot-evidence-pack.json"`) aggregating declared/approved `G0–G5` goals, governed rounds summary, thread summaries & SHA-256 chain verification status, live detached `--authority-dir` metadata, deterministic `pack_digest`, and V4.0 Charter honesty fields (`track_b_signoff_count: 0`, `track_b_total_nodes: 217`, `blocking_gates`, `cost_honesty_notice`, `ledger_honesty_notice`, `human_signoff_status: "unverified_engineering_evidence_pack_not_track_b_signoff"`). Engineering-only evidence export helping the Project Owner prepare `G40-H1 / G40-H2` reviews; never exposes `api_key` values or counts as Track B sign-off. |

#### Built-in `Cordon L0ReadOnly` Agent Tools

During `POST /api/personal/agent/threads/{id}/turns`, the runtime exposes only these **10 owner-scoped `Cordon L0ReadOnly` tools** (bounded to max 20 secret-free records per call; canonical dot names and `__` OpenAI-function aliases are both accepted; `L3Forbidden` actions are never exposed and any mutating intent emits a suspended `L1/L2` `consent_required` event):

| Tool Name (`OpenAI Alias`) | Risk Tier | Scope & Purpose |
| --- | :---: | --- |
| `personal.search_notes` (`personal__search_notes`) | `L0ReadOnly` | Searches the signed-in owner's private inbox notes and learned categories. |
| `personal.list_tasks` (`personal__list_tasks`) | `L0ReadOnly` | Inspects the signed-in owner's private personal tasks and active OPC rounds. |
| `personal.opc_overview` (`personal__opc_overview`) | `L0ReadOnly` | Inspects owner-local OPC CRM deals and self-recorded internal cashflow summary (explicitly marked as internal self-recorded ledger, not authoritative external revenue). Emits major-unit `*_formatted` currency strings (`quoted_formatted`, `paid_formatted`, `receivable_formatted` alongside `minor_unit_divisor: 100` and `amount_unit_note`) so models quote formatted major units instead of misreading `*_minor` integers. |
| `personal.list_reminders` (`personal__list_reminders`) | `L0ReadOnly` | Inspects pending/due personal reminders and recent daily briefings. |
| `personal.pilot_status` (`personal__pilot_status`) | `L0ReadOnly` | Inspects the owner's `G0–G5` goals count & latest approved chain, governed/accounted rounds count, settled artifacts, thread count, and explicit V4.0 Charter honesty block (`track_b_human_signoff: "0 / 217"`, `blocking_gates: ["G40-H1 / W164 / C01", "G40-H2 / W165 / C03"]`, `engineering_run_is_not_signoff: true`). |
| `workspace.search_mail` (`workspace__search_mail`) | `L0ReadOnly` | Searches enterprise mailbox messages belonging to the signed-in owner. |
| `workspace.search_docs` (`workspace__search_docs`) | `L0ReadOnly` | Searches collaborative workspace wiki documents visible to the signed-in user. |
| `workspace.list_calendar` (`workspace__list_calendar`) | `L0ReadOnly` | Lists upcoming workspace calendar events (`days_ahead`, `limit`) visible to the signed-in owner. |
| `workspace.list_approvals` (`workspace__list_approvals`) | `L0ReadOnly` | Lists multi-stage OA approval requests (`status`, `limit`) accessible to the signed-in owner. |
| `workspace.list_channels` (`workspace__list_channels`) | `L0ReadOnly` | Lists workspace channels and DMs visible to the signed-in owner (public channels or channels/DMs where the owner is a member; never exposes private channels the owner does not belong to), with optional recent messages (`limit`, `include_recent_messages`). |

#### Reviewable Proposed Assistant & Agent Actions (7 Total: `1 L1` + `6 L2`)

Both `propose_action` in `POST /api/personal/agent/threads/{id}/turns` and `POST /api/personal/assistant/run` stage mutations for explicit owner approval (`awaiting_consent` / `ProposedAssistantAction`) and never execute automatically:

| Action `kind` (`ProposedActionKind`) | Risk Tier | Scope & Guardrails |
| --- | :---: | --- |
| `create_reminder` (`CreateReminder`) | `L1` | Creates a personal reminder for the signed-in owner (`title`, `due_at`, optional recurrence). |
| `save_doc` (`SaveDoc`) | `L2` | Saves a structured collaborative document (`title`, `body`, optional `space_id`). |
| `create_mail_draft` (`CreateMailDraft`) | `L2` | Creates a draft in the signed-in owner's mailbox (`to`, `subject`, `body`). |
| `create_kanban_task` (`CreateKanbanTask`) | `L2` | Creates a workspace Kanban task (`title`, `description`, `priority`). |
| `record_opc_cashflow` (`RecordOpcCashflow`) | `L2` | Appends a SHA-256 hash-chained self-recorded internal OPC cashflow entry (`kind`, `amount_minor`, `currency`, `note`). |
| `create_calendar_event` (`CreateCalendarEvent`) | `L2` | Schedules a workspace calendar event (`title`, `start_at`, `end_at` with `end_at > start_at`, optional `location`, `room`, `description`). |
| `post_channel_message` (`PostChannelMessage`) | `L2` | Posts a message (`channel_id`, `content` <= 8000 chars) into a workspace channel after verifying owner channel visibility/membership and broadcasting over `/ws/workspace`. |

### Stage 5 Personal Assistant, Proactive Reminders, Briefings & OPC CRM / Self-Recorded Ledger

| Method & Path | Auth / Risk | Purpose |
| --- | --- | --- |
| `POST /api/personal/assistant/run` | Session (`L1`) | Runs the Personal Assistant across 7 daily/OPC task kinds with bounded cross-module context (`notes`, `mail`, `docs`, `tasks`, `calendar`, `opc_deals`) and optional `goal_key` binding (`409 Conflict` fail-closed if bound `G0–G5` goal is unconfirmed, stale, withdrawn, or detached authority rollback is detected). Gracefully falls back offline and returns a persisted `AssistantRun` with pending reviewable action proposals (`ProposedAssistantAction`). |
| `POST /api/personal/assistant/action` | Session (`L1` / `L2`) | Explicitly approves (executing any of the 7 reviewable actions with an audited `receipt_ref`: `CreateReminder` [`L1`] or `SaveDoc`, `CreateMailDraft`, `CreateKanbanTask`, `RecordOpcCashflow`, `CreateCalendarEvent`, `PostChannelMessage` [`L2`]) or rejects a pending proposed action (`404` if not found, `409` if already decided). |
| `GET /api/personal/briefing` | Session (`L0`) | Returns live daily briefing overview: due/upcoming reminders, today's events, unread mail, open tasks, open OPC deals, self-recorded OPC summary, and recent generated briefings. |
| `POST /api/personal/briefing/generate` | Session (`L1`) | Generates and persists a morning, evening, or ad-hoc `DailyBriefingRecord` via the resolved assistant model or deterministic offline fallback. |
| `POST /api/personal/reminders` | Session (`L1`, `201`) | Creates a personal reminder monitored by the 30-second background scheduler (pushing `assistant_reminder_due` events over `/ws/workspace` for browser/native notifications). |
| `PATCH /api/personal/reminders/{id}` | Session (`L1`) | Updates, snoozes, dismisses, or completes a personal reminder (advancing recurrence when configured). |
| `POST /api/personal/opc/deals` | Session (`L1`, `201`) | Creates an owner-local 6-stage OPC CRM client deal (`Lead → Proposal → Active → Delivered → Paid / Lost`). |
| `PATCH /api/personal/opc/deals/{id}` | Session (`L1`) | Updates stage, value, currency, notes, or contact metadata on an existing owner-local OPC CRM deal. |
| `POST /api/personal/opc/cashflow` | Session (`L1`, `201`) | Appends a SHA-256 hash-chained **self-recorded internal** OPC cashflow entry (`OpcCashflowEntry`). Proves local append-only integrity only — **not** an authoritative external revenue receipt (`C04`/`C12`). |
| `GET /api/personal/opc/summary` | Session (`L0`) | Computes multi-currency **self-recorded internal** OPC financial totals, open receivables, SHA-256 cashflow chain verification status, and inference token counters. Unmeasured local electricity, hardware wear, and overhead total costs remain explicitly `unknown` (never inferred as zero from local/free inference). |

### V2–V4 Private Inbox, Governed Rounds, `G0–G5` Goals & Detached Anti-Rollback Previews

| Method & Path | Risk Tier | Purpose |
| --- | --- | --- |
| `GET /api/personal` | `L0` | Loads the signed-in principal's private desk, preferences, redacted model/org defaults, inbox notes/rules, OPC rounds, expectations, goal declarations, dated preview capability, and local loopback model options. |
| `GET /api/personal/workflows` | `L0` (`office:admin`) | Reviews admin workflow outcome observations without running tools. |
| `POST /api/personal/commands` | `L1` / `L2` | Submits typed personal/OPC mutations: inbox notes (`capture`, `resolve`, `label`, `forget` [L2], `enable`/`rollback` [L2]), OPC rounds (`open`, `govern` [L2], `account` [L2] with optional RFC 3339 `deadline`, `verify` [L2], `close` [L2]), and full **`G0–G5` owner goals** (`kind: "goal"` → `propose` [L1], `approve` [L2], `withdraw` [L2]). |
| `POST /api/personal/confirm` | `L2` | Approves or declines a pending principal-local `L2HumanConsent` prompt returned by `/api/personal/commands`. |
| `POST /api/personal/goal-review` | `L0` | Read-only **`G0–G5` goal chain inspection** (`{ "id": "<uuid>", "version": 1 }` or `{}`). Always returns `read_only: true` and **`execution_authorization_issued: false`**. When `--authority-dir` is configured, verifies the Ed25519-signed detached authority log and returns `trust_state: "detached_authority_verified"` (or `"rollback_detected"` on rewound snapshots); when unanchored, returns `trust_state: "independent_head_unavailable"` and `report: "currentness_unknown"`. |
| `POST /api/personal/source-impact` | `L0` | Metadata-only **source withdrawal impact preview** (`{ "mode": "actual", "note_id": "<uuid>" }` or `{ "mode": "fixture" }`). Never leaks note bodies or mutates state (`read_only: true`, `action_taken: false`). With `--authority-dir`, audits the live `RevocationGraph` and detects rolled-back snapshots (`detached_authority_verified` / `rollback_detected`); without `--authority-dir`, fails closed (`independent_head_unavailable`, `can_resolve: false`). |
| `POST /api/personal/plan-preview` | `L0` | Previews intent candidates for a private note (`note_id`, optional `expected_source_revision` optimistic check) without modifying notes. |
| `POST /api/personal/compare-rounds` | `L0` | Compares recorded observations across two settled governed rounds (`before_id`, `after_id`), keeping unmeasured costs `unknown` and separating planned vs. self-reported human minutes (`0 ≠ unset`). |
| `POST /api/personal/improvement-preview` | `L0` | Read-only governed improvement replay preview (`{ "mode": "actual", "round_id": "<uuid>" }` or `{ "mode": "fixture" }`); never activates rules, mutates goal/authority/budget boundaries, or claims causal savings. |
| `POST /api/personal/dated-preview` | `L0` | Evaluates internal round signoffs at an explicit RFC 3339 timestamp (`{ "round_id": "<uuid>", "as_of": "2027-01-10T17:00:00+08:00" }`); never reads machine clock to guess intent or create reminders. |
| `POST /api/personal/suggest` | `L0` | Requests a single-note next-step suggestion from the configured loopback inference service (optional; inbox works without any model). |
| `POST /api/personal/magpie` | `L0` | Lists models advertised by the configured local loopback inference gateway. |
| `POST /api/personal/batch` | `L0` | Estimates material batch shortages without committing spend. |

---

## 7. Admin Configuration, Backup & Cryptographic Audit

| Method & Path | Auth | Purpose |
| --- | --- | --- |
| `GET /api/admin/backup` *(alias: `GET /api/admin/export`)* | Admin / Owner | Exports a SHA-256 verified portable workspace backup JSON with automatic **secret redaction** via `redacted_for_backup()` (stripping `omlx.api_key`, `org_defaults.default_model.api_key`, `llm_config.api_key`, `llm_binding`, `oidc_config.client_secret`, incoming/outgoing webhook signing secrets, and infrastructure tokens/passwords) while excluding `model-bindings/`, raw file blobs, and `--authority-dir`. |
| `POST /api/admin/restore` | Admin / Owner | Restores a verified workspace backup JSON via atomic hot-swap. *(Never overwrite `--authority-dir` when restoring an older `--data-dir` backup.)* |
| `POST /api/admin/compact` | Admin / Owner | Compacts the crash-safe WAL journal into a fresh atomic snapshot. |
| `GET /api/admin/storage` | Admin / Owner | Returns embedded storage, WAL, and blob store diagnostics (`StorageStats`). |
| `GET /api/admin/audit/verify` *(legacy: `GET /api/audit/verify`)* | Admin / Owner | Recomputes and cryptographically verifies the entire tamper-evident SHA-256 `Cordon` audit hash chain (plus detached authority anchor verification when `--authority-dir` is active), returning `valid`, `total_entries`, `head_hash`, `broken_at_index`, and optional `error`. |
| `GET /api/admin/audit/export` *(plus `GET /api/audit`)* | Admin / Owner | Exports the complete verified audit log for external SIEM ingestion, compliance archival, and offline chain verification. |
| `GET /api/admin/sso` · `PUT /api/admin/sso` | Admin / Owner | Reads or updates Enterprise OIDC SSO configuration (PKCE `S256`, issuer, client credentials, `admin_groups`). |
| `GET /api/admin/registration` · `PUT /api/admin/registration` | Admin / Owner | Reads or updates `RegistrationPolicyConfig` (`InviteOnly`, `DomainAllowlist`, `Open`, allowed domains, email verification toggle). |
| `GET /api/admin/mail-server` · `PUT /api/admin/mail-server` · `POST /api/admin/mail-server/test` | Admin / Owner | Configures `InternalOnly`, `ExternalSmtp`, or `ManagedMox` mail transport (and inbound mail relay credentials) and runs a live SMTP probe. |
| `GET /api/admin/llm` · `PUT /api/admin/llm` · `POST /api/admin/llm/test` | Admin / Owner | Configures and tests the pluggable OpenAI-compatible / Ollama / vLLM Copilot backend. |

---

## Quick Verification Examples

```bash
# 1. Check health, version, and OpenAPI 3.1 discovery
curl -fsS http://127.0.0.1:8787/api/health
curl -fsS http://127.0.0.1:8787/api/version
curl -fsS http://127.0.0.1:8787/api/openapi.json | head -c 256

# 2. Deliver an authenticated inbound enterprise email (RFC 2606 placeholders)
curl -fsS -X POST "https://workdeck.example.com/api/mail/inbound" \
  -H "Content-Type: application/json" \
  -H "X-Workdeck-Inbound-Token: replace-with-high-entropy-token" \
  -d '{
    "from": "partner@example.org",
    "to": ["alice@example.com"],
    "subject": "Quarterly Review",
    "body": "Please review the attached agenda before Monday.",
    "message_id": "<review-2026-q4@example.org>"
  }'
```
