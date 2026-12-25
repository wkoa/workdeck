# Deploying Workdeck 1.0.0 for Teams of All Sizes

Workdeck is designed so **any team — from a 5-person startup to a 500-person organization — can self-host an Agent-Native office workspace, WebRTC meeting server, and Android conference panel operations suite out of the box** under `MIT OR Apache-2.0`.

No external PostgreSQL, Redis, RabbitMQ, or proprietary media server is required to get started: `workdeck-server` ships an embedded, crash-safe pure-Rust persistence layer (`workdeck-storage`) with atomic snapshots, append-only event journals, content-addressed file attachments, HMAC-SHA256 session security, and a detached Ed25519 anti-rollback authority anchor (`--authority-dir`).

> **Upgrading from `v0.5.0`?** Read [UPGRADING-TO-1.0.md](UPGRADING-TO-1.0.md) first for the backup checklist, automatic `schema_version` forward migration, and `--authority-dir` volume provisioning steps.

---

## Personal & OPC Agent-Native V4 Workspace

See [AGENT-NATIVE-V2.md](AGENT-NATIVE-V2.md) and the V4 guides ([Goals & Dates](AGENT-NATIVE-V4-GOALS-DATES.md), [Source Impact](AGENT-NATIVE-V4-SOURCE-IMPACT.md), [Governed Rounds](AGENT-NATIVE-V4-GOVERNED-ROUND.md), [Evidence Previews](AGENT-NATIVE-V4-EVIDENCE-PREVIEWS.md)) for the personal workspace, accountable owner goal declarations, consent, versioned feedback, and migration checks. Exercise restores on a copy before changing an existing deployment. Portable workspace exports exclude locally bound model credentials, raw file blobs, host-side executor bindings, and workflow trace directories.

## Option 1: Instant Single-Binary Trial (`--demo`, 30 Seconds)

Try every feature locally with pre-seeded channels, collaborative docs, Kanban tasks, multi-stage OA approvals, calendar room bookings, AI Copilot, Waybook SOPs, and an in-process simulated Android conference panel (`panel-room-301`):

```bash
cargo run -p workdeck-server -- --demo --bind 127.0.0.1:8787
```

Open `http://127.0.0.1:8787` in your browser and switch between Demo Personas (`Alice · Admin`, `Bob · Member`, `Carol · IT Ops`) to experience real-time multi-user messaging, multi-stage OA approvals, WebRTC meetings, and Ed25519 HITL conference panel approvals.

---

## Option 2: Persistent Single-Binary Deployment (Small Teams, 5–50 Users)

Persist all users, sessions, channels, messages, attachments, documents, tasks, approvals, calendar bookings, SOP checkpoints, and audit trails inside `--data-dir`, while storing the detached Ed25519 anti-rollback authority anchor in a **separate directory or filesystem** via `--authority-dir` (or `WORKDECK_AUTHORITY_DIR`):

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

1. Open `http://127.0.0.1:8787`.
2. Complete the **First-Run Workspace Setup Wizard** (creates your Organization + initial `Owner` admin account with salted PBKDF2-SHA256 password hashing).
3. Generate invite links from **Directory & Admin** to onboard team members.
4. Export SHA-256 verified workspace snapshots anytime from **Directory & Admin → Export Backup** (or back up `/var/lib/workdeck-data/` separately from `/var/lib/workdeck-authority/`).

---

## Option 3: Production HTTPS + WSS via Docker Compose & Caddy (50–500 Users)

For production access over `https://` and `wss://` (required for browser WebRTC `getUserMedia` / `getDisplayMedia` across remote devices, installable PWA service worker registration, and Android conference panels over TLS):

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml up -d --build
```

What this brings up automatically:
- **Caddy (Apache-2.0)**: automatic Let's Encrypt TLS 1.2/1.3 certificates, HTTP/2, WebSocket streaming (`flush_interval -1`) with verified forwarding headers (`X-Forwarded-Proto`, `X-Forwarded-Host`, `X-Real-IP`), and HSTS.
- **`workdeck-server`**: binds internally on `:8787`, enforces CSWSH `Origin` allowlisting (`--allowed-origin https://$WORKDECK_DOMAIN`), per-request CSP nonces, `COOP`/`CORP` isolation, pure-Rust auth rate limiting, Prometheus `/metrics`, OpenAPI discovery (`/api/openapi.json`), and mounts **two separate Docker volumes**:
  - `workdeck_data` → `/var/lib/workdeck-data` (workspace snapshots, WAL, blobs, Waybook traces)
  - `workdeck_authority` → `/var/lib/workdeck-authority` (detached Ed25519 anti-rollback authority anchor)

---

## Detached Ed25519 Anti-Rollback Authority Anchor (`--authority-dir`)

Workdeck `1.0.0` separates workspace data persistence (`--data-dir`) from cryptographic owner-authority state (`--authority-dir` / `WORKDECK_AUTHORITY_DIR`).

### Architecture & Configuration

- **CLI flag**: `--authority-dir /var/lib/workdeck-authority`
- **Environment variable**: `WORKDECK_AUTHORITY_DIR=/var/lib/workdeck-authority` (used automatically when `--authority-dir` is omitted; the CLI flag takes precedence when both are set).
- **Physical separation**: Mount `/var/lib/workdeck-authority` on a **physically separate volume, encrypted partition, or host block device** from `/var/lib/workdeck-data`, restricted to `chmod 0700` (with `0600` key/head/log files) and owned exclusively by the `workdeck` service account. At startup, Workdeck fails closed if `--authority-dir` equals, nests inside, or contains `--data-dir` (including through symlinks).
- **Purpose**: Stores the detached Ed25519 authority keypair and monotonic anti-rollback watermark/log independently of workspace JSON snapshots. Even if an attacker or misconfigured backup job reverts `/var/lib/workdeck-data` to an older snapshot, Workdeck checks the live authority anchor and refuses to silently accept rolled-back owner goals, approvals, or governance state.

### Backup & Restore Rules (Critical)

1. **NEVER overwrite `--authority-dir` when restoring an older `--data-dir` snapshot.** Restoring an older copy of `/var/lib/workdeck-authority` alongside an older `/var/lib/workdeck-data` rewinds the monotonic watermark and defeats anti-rollback protection.
2. **Maintain separate backup policies and access controls** for `workdeck_data` and `workdeck_authority`. Routine workspace backups (`POST /api/admin/restore` or volume snapshots) must target **only** `workdeck_data`.
3. **Keep the live `authority-dir` intact on snapshot restore**: when recovering `/var/lib/workdeck-data` from a verified backup, leave `/var/lib/workdeck-authority` untouched so Workdeck surfaces any watermark mismatch explicitly rather than trusting rewound state.
4. **Planned host migration / disaster recovery**: stop the old `workdeck-server` instance completely before copying the **latest** `/var/lib/workdeck-authority` state to the replacement host so two active instances never fork the monotonic counter.

### Enabling Enterprise TURN Relay for Strict Corporate NATs (Optional)

For WebRTC meetings across restrictive corporate firewalls or symmetric NATs, start the bundled BSD-3-Clause `coturn` profile alongside Workdeck after editing [deploy/coturn/turnserver.conf](../deploy/coturn/turnserver.conf):

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml --profile turn up -d --build
```

### Enabling Self-Hosted Enterprise Mail with Mox (Optional)

To bundle an all-in-one, **`MIT`-licensed** SMTP/IMAP/DKIM/DMARC/ACME mail server alongside Caddy and Workdeck, enable the `--profile mail` Compose profile (can be combined with `--profile turn`). See [deploy/mox/README.md](../deploy/mox/README.md) and the section below for full DNS and in-app setup details:

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml --profile mail up -d --build
```

---

## In-App Infrastructure, Domain & Enterprise Mail Setup

Workspace `Owner` and `Admin` users can configure member onboarding policies, outbound/enterprise email delivery, and managed servers/domains directly inside Workdeck (**Directory & Admin → Infrastructure & Mail**) with zero manual restarts.

### 1. Registration Policy & Email Verification Codes

Control who can join your workspace by choosing one of three **Registration Policies**:

- **`Invite Only`** *(recommended default for private teams)*: new accounts require an unexpired admin-issued invite token.
- **`Domain Allowlist`**: self-service sign-up is permitted exclusively for email addresses matching approved corporate domains (for example, `example.com` or `eng.example.com`).
- **`Open`**: open self-registration for public or community workspaces.

Pair any registration mode with **Email Verification Codes** so Workdeck sends a time-limited one-time verification code over your configured mail transport before activating a new user account or confirming corporate domain membership.

### 2. Mail Transport: External SMTP or Self-Hosted MIT Mox

Workdeck supports two strictly permissively licensed enterprise mail topologies:

1. **External SMTP (Corporate Mail Provider)**:
   - Configure your existing corporate mail relay directly in-app: SMTP hostname (e.g., `smtp.example.com`), port (`465` Implicit TLS or `587` STARTTLS), authentication credentials, and verified sender address (e.g., `noreply@example.com`).
   - Run an in-app **SMTP Health Probe / Test Delivery** to confirm TLS negotiation and authentication before enabling email verification codes.
2. **Self-Hosted MIT Mox Mail Server (`--profile mail`)**:
   - Launch the bundled clean-room **[Mox](https://www.xmox.nl/)** container (`r.xmox.nl/mox:latest`, **`MIT`** license) via `docker compose -f deploy/docker-compose.prod.yml --profile mail up -d` (exposing ports `25`, `465`, `587`, and `993` with persistent `mox_data:/data` storage).
   - Follow [deploy/mox/README.md](../deploy/mox/README.md) to run `mox quickstart`, publish your `A`, `MX`, `SPF`, `DKIM`, and `DMARC` records (using your production IP in place of RFC 5737 placeholders such as `198.51.100.10`), and connect Workdeck's in-app SMTP settings to `mox:587` or `mail.example.com:465`.
   - Every service in the production stack remains 100% permissively licensed (`Workdeck`: `MIT OR Apache-2.0`, `Caddy`: `Apache-2.0`, `Coturn`: `BSD-3-Clause`, `Mox`: `MIT`).

### Inbound Enterprise Mail Webhook (`POST /api/mail/inbound`)

To route incoming external emails from Mox, Postfix/OpenSMTPD delivery scripts, or an external mail relay directly into Workdeck Webmail, configure your relay to POST JSON payloads to `POST /api/mail/inbound`:

- **Authentication**: Supply **either** the shared secret token header `X-Workdeck-Inbound-Token: <configured-inbound-token>` (verified in constant time) **or** a signed relay request (HMAC-SHA256 signature over the raw request body using your configured inbound relay secret). Unauthenticated or invalidly signed deliveries are rejected with `401 Unauthorized`.
- **Example relay call (RFC 2606 placeholders)**:

```bash
curl -fsS -X POST "https://workdeck.example.com/api/mail/inbound" \
  -H "Content-Type: application/json" \
  -H "X-Workdeck-Inbound-Token: replace-with-high-entropy-token" \
  -d '{
    "from": "partner@example.org",
    "to": ["alice@example.com"],
    "subject": "Quarterly Security Review",
    "body": "Attached is the review checklist for next week."
  }'
```

- **Security & routing behavior**: `workdeck-server` enforces strict payload size bounds, resolves recipients strictly against active workspace accounts, applies Workdeck's safe MIME / attachment policy, persists the message into each recipient's `Inbox`, and pushes a live notification over `/ws/workspace`.

### 3. Managed Domains, Servers & Autonomous Agent Maintenance

Register your **Managed Domains** (e.g., `example.com`, `workdeck.example.com`, `mail.example.com`) and **Managed Servers** (e.g., application host `203.0.113.10`, mail host `198.51.100.10`) inside Workdeck so the built-in **AI Copilot** and executable **Waybook Living SOPs** can continuously monitor and maintain your infrastructure under `Cordon`'s `L0–L3` capability tiers:

- **Continuous Read-Only Monitoring (`L0`)**:
  - Audits DNS posture (`infra.domain.audit_dns`) across `MX`, `SPF`, `DKIM`, and `DMARC` records to catch missing records, alignment regressions, or propagation drift.
  - Probes managed server reachability, TLS certificates, and SMTP submission health so delivery issues surface proactively before users notice.
- **Built-In Waybook SOPs (`infra-domain-mail-setup` & `infra-mail-dkim-rotation`)**:
  - `infra-domain-mail-setup`: guides end-to-end verification of `A`/`MX`/`SPF`/`DKIM`/`DMARC` records and SMTP delivery with durable `human_gate` checkpoints.
  - `infra-mail-dkim-rotation`: orchestrates staged, zero-downtime DKIM key rotation (publishing the new selector, verifying DNS propagation, activating signing, and retiring the old key).
- **Ed25519 Human-in-the-Loop Approvals (`L2HumanConsent`)**:
  - Every mutating infrastructure operation — including reconciling missing/drifted DNS records (`infra.domain.apply_dns`) and rotating DKIM signing keys (`infra.mail.rotate_dkim`) — pauses and generates a single-use **Ed25519-signed approval card** in Workdeck's Approvals Center. Nothing changes until a workspace administrator explicitly approves it, and every decision is chained into Workdeck's tamper-evident SHA-256 audit log.
- **Unconditional Hard-Deny Boundary (`L3Forbidden`)**:
  - Catastrophic zone destruction (`infra.domain.delete_zone`) is permanently hard-denied at `L3Forbidden`, never exposed to the AI Copilot or MCP `tools/list`, and cannot be invoked by any prompt or automated workflow.

---

## Connecting Android Conference Panels (Device Owner MDM)

See [android-agent/README.md](../android-agent/README.md) for full APK build and provisioning steps:

1. Install the open-source APK (`org.workdeck.panelagent`) on the Android conference panel.
2. Provision Device Owner once via ADB (zero vendor fees, unlocks silent verified OTA updates, Kiosk lock-task, and safe remote reboot):
   ```bash
   adb shell dpm set-device-owner org.workdeck.panelagent/.mdm.PanelDeviceAdminReceiver
   ```
3. Point the panel app to `wss://<your-workdeck-domain>` (or `ws://<host>:8787` in a lab).
4. Once connected, the panel automatically appears in **Conference Panels & Casting**, can be booked directly from **Calendar & Meetings**, accepts 6-digit **Wireless Cast** codes without extra permissions, and enforces explicit consent before remote touch/hardware control.

---

## Connecting External AI Agents via MCP

Workdeck exposes its `Cordon` capability bus as a standard JSON-RPC 2.0 **Model Context Protocol (MCP)** endpoint at `POST /api/mcp`:

- External AI clients (Antigravity, Claude, Cursor, Gemini CLI) inherit the authenticated user's RBAC scopes (`principal ∩ agent`), can inspect workspace state and create tasks/docs/meetings (`L0`/`L1`), and automatically trigger human-in-the-loop Ed25519 approval cards (`L2`) in Workdeck's Approvals Center for sensitive device and infrastructure operations.
- `L3Forbidden` actions (such as `panel.factory.reset` and `infra.domain.delete_zone`) are never exposed in `tools/list` and are unconditionally hard-denied.

---

## Cryptographic Audit Verification, Export & OpenAPI Discovery

Workdeck `1.0.0` exposes machine-verifiable compliance and discovery endpoints for security teams and automation platforms:

| Endpoint | Auth | Purpose |
| --- | --- | --- |
| `GET /api/admin/audit/verify` | Admin / Owner | Recomputes and verifies the entire tamper-evident SHA-256 audit hash chain (OA approvals, `Cordon` Ed25519 `L2` decisions, infrastructure actions, and personal governance records), returning validity, entry count, and chain head digest. *(Legacy `/api/audit/verify` remains available for backward compatibility.)* |
| `GET /api/admin/audit/export` | Admin / Owner | Exports the complete verified audit log for external SIEM ingestion, compliance archival, and offline hash-chain verification. |
| `GET /api/openapi.json` | Public / Read-Only | Serves the machine-readable OpenAPI specification for Workdeck's REST API surface (suitable for client generation, API gateways, and automated contract checks). |
| `GET /metrics` | Monitoring | Exposes Prometheus text-format runtime metrics (HTTP request counters, active WebSockets, storage stats). |
| `GET /api/version` | Public / Read-Only | Returns server version, active web asset source (`disk` / `embedded`), and runtime diagnostics. |

---

## HTTP Security Headers & Browser Isolation

Every HTTP response from `workdeck-server` and `deploy/Caddyfile` enforces defense-in-depth browser isolation out of the box:

- **Per-Request CSP Nonces (`Content-Security-Policy`)**: HTML responses receive a fresh 128-bit cryptographic nonce (`script-src 'self' 'nonce-...'`, `object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`) with zero `unsafe-inline` scripts and zero `innerHTML` sinks.
- **Cross-Origin Isolation (`COOP` & `CORP`)**: `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Resource-Policy: same-origin` isolate the workspace browsing context and block unauthorized cross-origin resource reads.
- **HSTS (`Strict-Transport-Security`)**: Enforced at the Caddy TLS edge (`max-age=31536000; includeSubDomains`) and paired with `; Secure; HttpOnly; SameSite=Lax` session cookies whenever `X-Forwarded-Proto: https` is present.
- **Logout Session Hygiene (`Clear-Site-Data`)**: `POST /api/auth/logout` immediately revokes the server-side HMAC session token, clears the session cookie, and sends `Clear-Site-Data: "cookies", "storage"` so shared browsers retain zero cached credentials or workspace state.
- **Additional Baseline Hardening**: `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: strict-origin-when-cross-origin`, `Permissions-Policy: camera=(self), microphone=(self), display-capture=(self), geolocation=()`, CSWSH `Origin` allowlisting (`--allowed-origin`), and bounded pure-Rust auth rate limiting (`429 Too Many Requests` + `Retry-After`).
