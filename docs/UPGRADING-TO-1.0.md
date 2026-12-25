# Upgrading Workdeck from `v0.5.0` to `v1.0.0` GA

This guide provides a concise, operator-focused upgrade path from Workdeck `v0.5.0` to **`v1.0.0` GA** across the Server/Web stack, Android Conference Panel Agents, Desktop Tauri 2 clients, and downstream Rust crate consumers.

---

## 1. Pre-Upgrade Backup Checklist

Complete every step below **before** replacing binaries or pulling `v1.0.0` containers:

1. **Export a verified workspace backup** from **Directory & Admin → Export Backup** (or `GET /api/admin/backup`) and record its SHA-256 digest.
2. **Stop writes cleanly** by shutting down `workdeck-server` (`docker compose -f deploy/docker-compose.prod.yml stop workdeck` or `systemctl stop workdeck-server`).
3. **Snapshot the full `--data-dir` directory** (not just the JSON export — blobs, Waybook checkpoints, session keys, and `model-bindings/` live alongside the snapshot file):
   ```bash
   tar -czf workdeck-v0.5.0-data-backup.tar.gz -C /var/lib workdeck-data
   sha256sum workdeck-v0.5.0-data-backup.tar.gz > workdeck-v0.5.0-data-backup.tar.gz.sha256
   ```
4. **Test the upgrade on a scratch copy first** (`--data-dir /tmp/workdeck-upgrade-test --authority-dir /tmp/workdeck-authority-test`) and verify `GET /api/admin/audit/verify` returns `valid: true` before switching production traffic.
5. **Confirm your reverse proxy** passes `X-Forwarded-Proto`, `X-Forwarded-Host`, and `X-Real-IP` (updated in [deploy/Caddyfile](../deploy/Caddyfile)).

---

## 2. Automatic Snapshot `schema_version` Forward Migration

Workdeck `1.0.0` upgrades persisted storage files automatically on first startup with zero manual SQL scripts:

- **Storage envelope migration (`schema_version` `0 -> 1`)**: Pre-`1.0.0` unversioned `workdeck-storage` `AtomicJsonStore` files default to `schema_version = 0` on load and automatically forward-migrate to `schema_version = 1` on the next atomic write.
- **Workspace snapshot forward migration**: Legacy `v0.5.0` `PersistedWorkspaceSnapshot` records (omitted or `schema_version = 1`) are automatically preserved as a digest-named pre-upgrade copy inside `--data-dir` and migrated forward to the `1.0.0` workspace schema (`schema_version = 2`), adding personal/OPC governance and operations structures without dropping existing channels, docs, mail, drive files, tasks, approvals, or audit logs.
- **Fail-closed safety**: Unknown future `schema_version` values are rejected immediately without mutating on-disk files. Do **not** downgrade a migrated `--data-dir` back onto a `v0.5.0` binary; if rollback is ever required, restore from your pre-upgrade `v0.5.0` full-directory backup on an isolated directory.
- **Model bindings note**: Server-side LLM credentials are stored under `<data-dir>/model-bindings/` (`0600`) and excluded from portable workspace JSON exports. Re-bind credentials after restoring a portable JSON export onto a new host.

---

## 3. Provisioning the Physically Separate `--authority-dir` Volume

Workdeck `1.0.0` introduces a **Detached Ed25519 Anti-Rollback Authority Anchor** configured via `--authority-dir /var/lib/workdeck-authority` (or environment variable `WORKDECK_AUTHORITY_DIR=/var/lib/workdeck-authority`).

### Docker Compose (`deploy/docker-compose.prod.yml` & `docker-compose.yml`)

The `1.0.0` Compose files mount **two distinct volumes**:
- `workdeck_data` → `/var/lib/workdeck-data` *(note: if your existing `v0.5.0` deployment mounted `workdeck_data:/data`, either migrate its contents or keep the named volume `workdeck_data` — Docker mounts the same named volume cleanly at `/var/lib/workdeck-data`!)*
- `workdeck_authority` → `/var/lib/workdeck-authority` *(new physically separate volume)*

Update your Compose configuration and bring the stack up:

```bash
WORKDECK_DOMAIN=workdeck.example.com \
  docker compose -f deploy/docker-compose.prod.yml up -d --build
```

For high-assurance deployments, bind `workdeck_authority` to an independent encrypted disk or host volume separate from `workdeck_data`.

### Bare-Metal / `systemd` Deployments

Create a dedicated directory owned by the `workdeck` service user with mode `0700` on a separate mount point if available:

```bash
sudo install -d -o workdeck -g workdeck -m 0700 /var/lib/workdeck-authority
```

Pass `--authority-dir /var/lib/workdeck-authority` (or set `WORKDECK_AUTHORITY_DIR=/var/lib/workdeck-authority`) in your service unit alongside `--data-dir /var/lib/workdeck-data`. Startup fails closed if `--authority-dir` equals, nests inside, or contains `--data-dir` (including via symlinks), and Unix permissions are enforced at `0700` on the directory and `0600` on anchor files.

### Golden Rule for Backups & Restores

> **NEVER overwrite `--authority-dir` when restoring an older `--data-dir` snapshot.**
> Keeping the live `authority-dir` intact ensures Workdeck detects rolled-back workspace snapshots instead of silently rewinding owner goal confirmations or governance watermarks. See [docs/DEPLOYMENT.md](DEPLOYMENT.md#detached-ed25519-anti-rollback-authority-anchor---authority-dir) for full disaster-recovery rules.

---

## 4. Upgrading Clients (Android Panel Agents & Desktop Tauri 2)

### Android Conference Panel Agent (`v0.5.0` → `v1.0.0`, `versionCode` `5` → `10000`)

The `1.0.0` Android Conference Panel Agent (`org.workdeck.panelagent`) advances to **`versionName = "1.0.0"`** and **`versionCode = 10000`** (jumping cleanly from `versionCode = 5` to reserve wide patch/minor headroom while satisfying `Weir`'s strict monotonic `versionCode` check).

1. **Recommended (Device Owner Silent OTA via `Weir`)**:
   - Download `workdeck-panel-agent-v1.0.0-release.apk` and verify its digest against `SHA256SUMS.txt`.
   - Sign the release manifest with your pinned Ed25519 OTA authority key and publish it through Workdeck's **Conference Panels & Casting → OTA Rollout** console.
   - Because `10000 > 5` and the signing certificate SHA-256 matches your existing pin, Device Owner panels verify and apply the update silently with zero rollback risk.
2. **Manual / Lab Upgrade via ADB**:
   ```bash
   adb install -r workdeck-panel-agent-v1.0.0-release.apk
   ```
   *(Device Owner assignment and existing `workdeck-panel-provision-v1` server URL / OTA pin configuration are preserved across in-place upgrades when signed with the same release keystore.)*

### Native Desktop Client (Tauri 2 `v1.0.0`)

1. Download the `v1.0.0` installer for your platform (`workdeck-desktop-v1.0.0-<platform>-*`, verified against `SHA256SUMS.txt`):
   - **macOS (Apple Silicon & Intel)**: `.dmg`
   - **Windows (`x86_64`)**: `.msi` / `.exe`
   - **Linux (`x86_64`)**: `.deb` / `.AppImage`
2. Install over `v0.5.0`. Saved remote server profiles remain intact, while the bundled local `workdeck-server` sidecar updates to `1.0.0` automatically.
3. New in Desktop `1.0.0`: built-in **`Weir`** signed update manifest verification and consent-first **`Telepane`** desktop remote assist support.

---

## 5. Notes for Rust Consumers (`wkoa/trestle` `1.0.0` & `trestle-agent-cli`)

If you embed Workdeck crates (`workdeck-storage`, `workdeck-core`, `workdeck-server`, `workdeck-android-core`) or build custom integrations against `wkoa/trestle`:

- **MSRV bump**: Workspace minimum supported Rust version is **`1.89`** (`rust-version = "1.89"`).
- **`wkoa/trestle` `1.0.0` pin**: All foundation crates from `wkoa/trestle` are updated from `0.1.0` to **`1.0.0`** (pinned at commit `53c0220c34fb63762635607179ea0cb9a33f488d`), including `workgraph-schema`'s detached `authority_log` support and `base64 = "0.23"`.
- **Crate rename (`agent-runtime-cli` → `trestle-agent-cli`)**: To resolve a `crates.io` package name collision, `agent-runtime-cli` was renamed to **`trestle-agent-cli`** in `wkoa/trestle` `1.0.0`. Update any downstream `Cargo.toml` entries and imports accordingly:
  ```toml
  # Before (v0.5.0)
  agent-runtime-cli = "0.1.0"

  # After (v1.0.0)
  trestle-agent-cli = "1.0.0"
  ```
  ```rust
  // Update Rust imports:
  use trestle_agent_cli::JsonlExecutor;
  ```
- **Publishing order**: When publishing Workdeck crates to `crates.io`, ensure all `wkoa/trestle` `1.0.0` crates are published first, then run `python3 scripts/publish_crates.py --execute` (which defaults to `--version 1.0.0` and automatically stages optional `web/sw.js` alongside the embedded PWA assets).

---

## 6. Post-Upgrade Verification

After starting `workdeck-server` `1.0.0`, confirm every check passes:

1. `GET /api/version` reports `1.0.0`.
2. `GET /api/admin/audit/verify` returns `valid: true` across the full SHA-256 audit chain.
3. `GET /api/openapi.json` returns the OpenAPI specification (`200 OK`).
4. `/var/lib/workdeck-authority` exists, is mounted separately from `/var/lib/workdeck-data`, and contains the initialized detached authority anchor files with restricted (`0700`) permissions.
5. Connected Android panels report `v1.0.0` (`versionCode = 10000`) in **Conference Panels & Casting** and pass wireless casting + `Weir` verification checks.
