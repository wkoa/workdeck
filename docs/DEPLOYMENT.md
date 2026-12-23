# Deploying Workdeck for Teams of All Sizes

Workdeck is designed so **any team — from a 5-person startup to a 500-person organization — can self-host an Agent-Native office workspace, WebRTC meeting server, and Android conference panel operations suite out of the box** under `MIT OR Apache-2.0`.

No external PostgreSQL, Redis, RabbitMQ, or proprietary media server is required to get started: `workdeck-server` ships an embedded, crash-safe pure-Rust persistence layer (`workdeck-storage`) with atomic snapshots, append-only event journals, content-addressed file attachments, and HMAC-SHA256 session security.

---

## Option 1: Instant Single-Binary Trial (`--demo`, 30 Seconds)

Try every feature locally with pre-seeded channels, collaborative docs, Kanban tasks, multi-stage OA approvals, calendar room bookings, AI Copilot, Waybook SOPs, and an in-process simulated Android conference panel (`panel-room-301`):

```bash
cargo run -p workdeck-server -- --demo --bind 127.0.0.1:8787
```

Open `http://127.0.0.1:8787` in your browser and switch between Demo Personas (`Alice · Admin`, `Bob · Member`, `Carol · IT Ops`) to experience real-time multi-user messaging, multi-stage OA approvals, WebRTC meetings, and Ed25519 HITL conference panel approvals.

---

## Option 2: Persistent Single-Binary Deployment (Small Teams, 5–50 Users)

Persist all users, sessions, channels, messages, attachments, documents, tasks, approvals, calendar bookings, SOP checkpoints, and audit trails inside a local directory:

```bash
cargo build --release -p workdeck-server
./target/release/workdeck-server \
  --bind 127.0.0.1:8787 \
  --web-dir ./web \
  --data-dir ./workdeck-data
```

1. Open `http://127.0.0.1:8787`.
2. Complete the **First-Run Workspace Setup Wizard** (creates your Organization + initial `Owner` admin account with salted PBKDF2-SHA256 password hashing).
3. Generate invite links from **Directory & Admin** to onboard team members.
4. Export SHA-256 verified workspace snapshots anytime from **Directory & Admin → Export Backup** (or back up `./workdeck-data/`).

---

## Option 3: Production HTTPS + WSS via Docker Compose & Caddy (50–500 Users)

For production access over `https://` and `wss://` (required for browser WebRTC `getUserMedia` / `getDisplayMedia` across remote devices and Android conference panels over TLS):

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml up -d --build
```

What this brings up automatically:
- **Caddy (Apache-2.0)**: automatic Let's Encrypt TLS certificates, HTTP/2, WebSocket streaming (`flush_interval -1`), and HSTS.
- **`workdeck-server`**: binds internally on `:8787`, enforces CSWSH `Origin` allowlisting (`--allowed-origin https://$WORKDECK_DOMAIN`), per-request CSP nonces, pure-Rust auth rate limiting, Prometheus `/metrics`, and stores all state + streaming attachment blobs in the `workdeck_data` Docker volume.

### Enabling Enterprise TURN Relay for Strict Corporate NATs (Optional)

For WebRTC meetings across restrictive corporate firewalls or symmetric NATs, start the bundled BSD-3-Clause `coturn` profile alongside Workdeck after editing [deploy/coturn/turnserver.conf](../deploy/coturn/turnserver.conf):

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml --profile turn up -d --build
```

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

- External AI clients (Antigravity, Claude, Cursor, Gemini CLI) inherit the authenticated user's RBAC scopes (`principal ∩ agent`), can inspect workspace state and create tasks/docs/meetings (`L0`/`L1`), and automatically trigger human-in-the-loop Ed25519 approval cards (`L2`) in Workdeck's Approvals Center for sensitive device operations.
- `L3Forbidden` actions (such as `panel.factory.reset`) are never exposed in `tools/list` and are unconditionally hard-denied.
