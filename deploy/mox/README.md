# Self-Hosted Enterprise Mail for Workdeck (Mox — MIT License)

Workdeck's production Compose stack includes an optional **`--profile mail`** service powered by **[Mox](https://www.xmox.nl/)** — a modern, self-contained, **`MIT`-licensed** all-in-one SMTP, IMAP, DKIM, DMARC, SPF, MTA-STS, and ACME mail server written in Go.

Pairing Workdeck (`MIT OR Apache-2.0`) with Caddy (`Apache-2.0`), Coturn (`BSD-3-Clause`), and Mox (`MIT`) provides a complete, 100% permissively licensed team collaboration, WebRTC meeting, and enterprise email stack with zero copyleft dependencies.

---

## 1. Enable the Mox Mail Profile

Start Workdeck + Caddy alongside the optional Mox container from the repository root:

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml --profile mail up -d
```

To enable both the WebRTC TURN relay (`--profile turn`) and Mox enterprise mail (`--profile mail`) together:

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml --profile turn --profile mail up -d
```

Persistent mail configuration, mailboxes, DKIM keys, and ACME state are stored in the `mox_data` Docker volume mounted at `/data`.

### First-Run Bootstrap

Run Mox's built-in quickstart inside the container to generate your initial configuration, admin credentials, DKIM signing keypair, and exact DNS records for your domain (using RFC 2606 / RFC 5737 placeholders below — replace with your real domain and public IP):

```bash
docker compose -f deploy/docker-compose.prod.yml --profile mail exec mox \
  mox quickstart admin@example.com
```

> **Note on Ports 80 / 443 with Caddy:** Because `caddy` binds host ports `80` and `443` in `deploy/docker-compose.prod.yml`, Mox's default `compose` mapping exposes mail ports (`25`, `465`, `587`, `993`). For automated TLS certificates on `mail.example.com`, configure Mox ACME via DNS-01 (or bind Mox's web/ACME listener on a dedicated public IPv4 address such as `198.51.100.10` while keeping `workdeck.example.com` on `203.0.113.10`).

---

## 2. Required Firewall & Host Ports

Open the following TCP ports on your mail host firewall (and verify your cloud provider permits outbound/inbound TCP `25` for SMTP delivery):

| Port | Protocol | Role | Direction |
| --- | --- | --- | --- |
| `25` | TCP | Server-to-server SMTP delivery (STARTTLS / MTA-STS) | Inbound & Outbound |
| `465` | TCP | Implicit-TLS SMTP Submission (SMTPS) for Workdeck & mail clients | Inbound |
| `587` | TCP | STARTTLS SMTP Submission (MSA) for Workdeck & mail clients | Inbound |
| `993` | TCP | Implicit-TLS IMAP (IMAPS) for desktop & mobile mail clients | Inbound |

Ensure your hosting provider's **reverse DNS (`PTR`)** record for the mail server's public IPv4 address (e.g., `198.51.100.10`) resolves cleanly back to `mail.example.com.`.

---

## 3. Required DNS Records

Configure the following baseline DNS records at your domain registrar or DNS provider (replace `example.com`, `mail.example.com`, `198.51.100.10`, and `<dkim-public-key-base64>` with your production values):

| Record | Host / Name | Value / Target | Purpose |
| --- | --- | --- | --- |
| `A` | `mail.example.com` | `198.51.100.10` | Resolves the mail hostname to the Mox server public IPv4 address |
| `MX` | `example.com` | `10 mail.example.com.` | Directs inbound email for `@example.com` to Mox |
| `TXT` (`SPF`) | `example.com` | `v=spf1 mx ip4:198.51.100.10 -all` | Authorizes `mail.example.com` to send mail for `example.com` |
| `TXT` (`DKIM`) | `workdeck._domainkey.example.com` | `v=DKIM1; k=ed25519; p=<dkim-public-key-base64>` | Publishes the active Mox DKIM public key for cryptographic message signing |
| `TXT` (`DMARC`) | `_dmarc.example.com` | `v=DMARC1; p=quarantine; rua=mailto:dmarc@example.com; adkim=s; aspf=s` | Enforces SPF/DKIM alignment and collects aggregate delivery reports (`p=reject` once verified) |

> **Tip:** You can also add an `A` record for `workdeck.example.com` pointing to `203.0.113.10` (or the same host IP if co-located) so Caddy issues HTTPS/WSS certificates automatically.

---

## 4. Connecting Workdeck to Mox

Once Mox is running and your submission mailbox (for example, `noreply@example.com`) is created:

1. Open Workdeck as a workspace `Owner` or `Admin` and navigate to **Directory & Admin → Infrastructure & Mail**.
2. Select **Self-Hosted Mox Mail Server** (or **SMTP**) and enter:
   - **SMTP Host**: `mox` (internal Compose network) or `mail.example.com`
   - **SMTP Port**: `587` (STARTTLS) or `465` (Implicit TLS)
   - **Sender Address**: `noreply@example.com`
   - **Credentials**: the submission username and password generated in Mox
3. Click **Send Test Email** to verify end-to-end delivery for registration verification codes, invite notifications, and OA approval alerts.
4. *(Optional — Inbound Webmail Delivery)* Configure Mox's incoming webhook or mail delivery hook to forward received messages to Workdeck's inbound webhook (`POST https://workdeck.example.com/api/mail/inbound`) authenticated with `X-Workdeck-Inbound-Token` or a signed relay header. See [docs/DEPLOYMENT.md](../../docs/DEPLOYMENT.md#inbound-enterprise-mail-webhook-post-apimailinbound).

---

## 5. Autonomous DNS Auditing & DKIM Maintenance via Workdeck's Infrastructure & Mail Agent

Registering your domain (`example.com`) and mail server (`198.51.100.10`) inside Workdeck enables the built-in **Infrastructure & Mail Agent** and **Waybook Living SOPs** (`infra-domain-mail-setup` and `infra-mail-dkim-rotation`) to maintain mail deliverability automatically under `Cordon`'s zero-trust `L0–L3` governance model:

| Capability | Cordon Tier | Behavior |
| --- | --- | --- |
| `infra.domain.audit_dns` | `L0` (Read-Only) | Continuously inspects `A`, `MX`, `SPF`, `DKIM`, and `DMARC` DNS records against expected Mox posture, detects drift or missing records, and produces an actionable diff without mutating anything. |
| `infra.domain.apply_dns` | `L2HumanConsent` | Proposes exact DNS record additions or updates to fix audited gaps. Execution is **strictly blocked** until an administrator signs a single-use **Ed25519 approval card** in Workdeck's Approvals Center. |
| `infra.mail.rotate_dkim` | `L2HumanConsent` | Orchestrates zero-downtime DKIM key rotation (stages the new selector DNS record, verifies propagation, switches active signing, and retires the expired selector) strictly behind an **Ed25519 human approval**. |
| `infra.domain.delete_zone` | `L3Forbidden` | **Permanently hard-denied.** Never exposed to AI Copilot or external MCP tools (`tools/list`), ensuring an autonomous workflow can never delete a production DNS zone. |

Every DNS audit, approval signature, applied change, and DKIM rotation checkpoint is recorded in Workdeck's tamper-evident SHA-256 audit log.
