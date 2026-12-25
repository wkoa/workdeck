//! Workdeck 1.0.0 GA end-to-end integration tests:
//! - Physically detached Ed25519 + SHA-256 authority anchor lifecycle & snapshot rollback detection
//! - Full owner-local G0–G5 goal chain review against detached authority anchor (never grants execution)
//! - Inbound mail delivery, cryptographic audit verification/export, OpenAPI 3.1, PWA `/sw.js`,
//!   Modern Web Guidance security headers (including conditional HSTS), and logout `Clear-Site-Data`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use uuid::Uuid;
use workdeck_server::app::{bind_and_prepare, ServerConfig};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct RunningServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> TestResult<Self> {
        let path = std::env::temp_dir().join(format!("workdeck-v1-ga-{label}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct EnvVarGuard {
    key: &'static str,
    previous: Option<String>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var(key).ok();
        std::env::set_var(key, value);
        Self { key, previous }
    }

    fn remove(key: &'static str) -> Self {
        let previous = std::env::var(key).ok();
        std::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

struct RawResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl RawResponse {
    fn text(&self) -> TestResult<String> {
        Ok(String::from_utf8(self.body.clone())?)
    }

    fn json(&self) -> TestResult<Value> {
        Ok(serde_json::from_slice(&self.body)?)
    }
}

async fn spawn_server(
    data_dir: Option<PathBuf>,
    authority_dir: Option<PathBuf>,
) -> TestResult<RunningServer> {
    let config = ServerConfig {
        bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        web_dir: PathBuf::from("nonexistent-web-dir-uses-fallback"),
        demo: false,
        data_dir,
        authority_dir,
        allowed_origins: Vec::new(),
        allow_local_webhooks: false,
    };
    let (addr, router, listener) = bind_and_prepare(config).await?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(RunningServer { addr, task })
}

async fn http_req(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    json_body: Option<&Value>,
) -> TestResult<RawResponse> {
    let mut stream = TcpStream::connect(addr).await?;
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v)?,
        None => Vec::new(),
    };
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if json_body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");

    stream.write_all(req.as_bytes()).await?;
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    stream.flush().await?;

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await?;
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed HTTP response: missing header terminator")?;
    let head = std::str::from_utf8(&raw[..sep])?;
    let body = raw[sep + 4..].to_vec();

    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("missing HTTP status line")?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .ok_or("missing HTTP status code")?
        .parse()?;

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    Ok(RawResponse {
        status,
        headers,
        body,
    })
}

fn extract_cookie(resp: &RawResponse) -> TestResult<String> {
    let set_cookie = resp
        .headers
        .get("set-cookie")
        .ok_or("missing Set-Cookie header")?;
    Ok(set_cookie
        .split(';')
        .next()
        .ok_or("empty Set-Cookie header")?
        .trim()
        .to_string())
}

async fn setup_owner(addr: SocketAddr, personal: bool) -> TestResult<String> {
    let resp = http_req(
        addr,
        "POST",
        "/api/auth/setup",
        &[],
        Some(&json!({
            "organization_name": "Example Studio",
            "display_name": "Alice Owner",
            "email": "alice@example.com",
            "password": format!("pw-{}", Uuid::new_v4()),
            "personal": personal,
        })),
    )
    .await?;
    assert_eq!(resp.status, 201, "setup failed: {}", resp.text()?);
    extract_cookie(&resp)
}

async fn personal_get(addr: SocketAddr, cookie: &str) -> TestResult<Value> {
    let resp = http_req(addr, "GET", "/api/personal", &[("Cookie", cookie)], None).await?;
    assert_eq!(resp.status, 200, "GET /api/personal: {}", resp.text()?);
    resp.json()
}

async fn personal_cmd(
    addr: SocketAddr,
    cookie: &str,
    rev: u64,
    command: Value,
) -> TestResult<RawResponse> {
    http_req(
        addr,
        "POST",
        "/api/personal/commands",
        &[("Cookie", cookie)],
        Some(&json!({
            "request_id": Uuid::new_v4(),
            "expected_revision": rev,
            "command": command,
        })),
    )
    .await
}

async fn personal_cmd_ok(
    addr: SocketAddr,
    cookie: &str,
    rev: u64,
    command: Value,
) -> TestResult<Value> {
    let resp = personal_cmd(addr, cookie, rev, command).await?;
    assert_eq!(resp.status, 200, "personal command: {}", resp.text()?);
    Ok(resp.json()?["target"].clone())
}

async fn personal_cmd_l2_approve(
    addr: SocketAddr,
    cookie: &str,
    rev: u64,
    command: Value,
) -> TestResult<Value> {
    let prompt = personal_cmd(addr, cookie, rev, command).await?;
    assert_eq!(
        prompt.status,
        202,
        "expected L2 consent prompt: {}",
        prompt.text()?
    );
    let request_id = prompt.json()?["consent"]["requestId"].clone();
    let confirm = http_req(
        addr,
        "POST",
        "/api/personal/confirm",
        &[("Cookie", cookie)],
        Some(&json!({
            "requestId": request_id,
            "approved": true,
        })),
    )
    .await?;
    assert_eq!(
        confirm.status,
        200,
        "L2 confirm failed: {}",
        confirm.text()?
    );
    confirm.json()
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> TestResult {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn e2e_v1_detached_authority_anchor_detects_snapshot_rollback() -> TestResult {
    let data_dir = TempDir::new("rollback-data")?;
    let authority_dir = TempDir::new("rollback-authority")?;
    let backup_dir = TempDir::new("rollback-backup")?;

    // Overlapping authority_dir (equal or nested inside data_dir) must fail closed on startup.
    let nested_auth = data_dir.path().join("authority");
    for bad_auth in [data_dir.path().to_path_buf(), nested_auth] {
        let bad_cfg = ServerConfig {
            bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            web_dir: PathBuf::from("nonexistent-web-dir-uses-fallback"),
            demo: false,
            data_dir: Some(data_dir.path().to_path_buf()),
            authority_dir: Some(bad_auth),
            allowed_origins: Vec::new(),
            allow_local_webhooks: false,
        };
        assert!(
            bind_and_prepare(bad_cfg).await.is_err(),
            "overlapping authority_dir must fail closed on startup"
        );
    }

    // 1. Start persistent server with physically detached authority_dir.
    let server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;
    let cookie = setup_owner(server.addr, true).await?;

    let initial = personal_get(server.addr, &cookie).await?;
    assert_eq!(initial["authority_anchor"]["configured"], true);
    assert_eq!(initial["authority_anchor"]["verified"], true);
    assert_eq!(initial["authority_anchor"]["rollback_detected"], false);
    assert_eq!(initial["authority_anchor"]["sequence"], 0);

    // 2. Open OPC (rev 1 -> 2, anchor seq 1) and capture a private note (rev 2 -> 3, anchor seq 2).
    let _opc = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({"kind": "inbox", "input": {"type": "open_opc"}}),
    )
    .await?;

    let capture_request_id = Uuid::new_v4();
    let capture_body = json!({
        "request_id": capture_request_id,
        "expected_revision": 2,
        "command": {"kind": "inbox", "input": {"type": "capture", "text": "Confidential quarterly roadmap note", "opc": true}}
    });
    let cap_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/commands",
        &[("Cookie", cookie.as_str())],
        Some(&capture_body),
    )
    .await?;
    assert_eq!(cap_resp.status, 200, "capture: {}", cap_resp.text()?);
    let note_id = cap_resp.json()?["target"].clone();

    // Idempotent replay of the exact same capture request_id must NOT duplicate anchor records.
    let replay_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/commands",
        &[("Cookie", cookie.as_str())],
        Some(&capture_body),
    )
    .await?;
    assert_eq!(replay_resp.status, 200);
    assert_eq!(replay_resp.json()?["replayed"], true);

    let after_capture = personal_get(server.addr, &cookie).await?;
    assert_eq!(after_capture["authority_anchor"]["configured"], true);
    assert_eq!(after_capture["authority_anchor"]["verified"], true);
    assert_eq!(after_capture["authority_anchor"]["sequence"], 2);
    assert_eq!(
        after_capture["authority_anchor"]["rollback_detected"],
        false
    );

    // Pre-forget source impact verifies cleanly against detached anchor.
    let before_impact = http_req(
        server.addr,
        "POST",
        "/api/personal/source-impact",
        &[("Cookie", cookie.as_str())],
        Some(&json!({"mode": "actual", "note_id": note_id})),
    )
    .await?
    .json()?;
    assert_eq!(before_impact["trust_state"], "detached_authority_verified");
    assert_eq!(before_impact["observed_note_status"], "present");
    assert_eq!(before_impact["can_resolve"], true);
    assert!(!before_impact
        .to_string()
        .contains("Confidential quarterly roadmap note"));

    // 3. Take a full backup of data_dir BEFORE forgetting the note.
    copy_dir_recursive(data_dir.path(), backup_dir.path())?;

    // 4. Forget the note via L2 consent -> detached authority records terminal Withdrawn (seq 3).
    let _forgot = personal_cmd_l2_approve(
        server.addr,
        &cookie,
        3,
        json!({"kind": "inbox", "input": {"type": "forget", "id": note_id}}),
    )
    .await?;

    let after_forget = personal_get(server.addr, &cookie).await?;
    assert_eq!(after_forget["authority_anchor"]["sequence"], 3);
    assert_eq!(after_forget["authority_anchor"]["verified"], true);
    assert_eq!(after_forget["authority_anchor"]["rollback_detected"], false);

    let withdrawn_impact = http_req(
        server.addr,
        "POST",
        "/api/personal/source-impact",
        &[("Cookie", cookie.as_str())],
        Some(&json!({"mode": "actual", "note_id": note_id})),
    )
    .await?
    .json()?;
    assert_eq!(
        withdrawn_impact["trust_state"],
        "detached_authority_verified"
    );
    assert_eq!(withdrawn_impact["observed_note_status"], "withdrawn");
    assert_eq!(withdrawn_impact["can_resolve"], false);

    // 5. Stop server, restore pre-forget data_dir snapshot while keeping detached authority_dir intact!
    drop(server);
    std::fs::remove_dir_all(data_dir.path())?;
    copy_dir_recursive(backup_dir.path(), data_dir.path())?;

    // 6. Restart server and verify anti-rollback detection fails closed.
    let restarted = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;

    let rolled_back_desk = personal_get(restarted.addr, &cookie).await?;
    assert_eq!(rolled_back_desk["authority_anchor"]["configured"], true);
    assert_eq!(rolled_back_desk["authority_anchor"]["verified"], true);
    assert_eq!(
        rolled_back_desk["authority_anchor"]["rollback_detected"],
        true
    );

    let rollback_impact = http_req(
        restarted.addr,
        "POST",
        "/api/personal/source-impact",
        &[("Cookie", cookie.as_str())],
        Some(&json!({"mode": "actual", "note_id": note_id})),
    )
    .await?;
    assert_eq!(rollback_impact.status, 200);
    let impact = rollback_impact.json()?;
    assert_eq!(impact["trust_state"], "rollback_detected");
    assert_eq!(impact["observed_note_status"], "withdrawn");
    assert_eq!(impact["can_resolve"], false);
    assert_eq!(impact["evidence_kind"], "detached_authority_log");
    assert!(!impact
        .to_string()
        .contains("Confidential quarterly roadmap note"));

    Ok(())
}

#[tokio::test]
async fn e2e_v1_full_g0_to_g5_goal_chain_with_detached_anchor() -> TestResult {
    let data_dir = TempDir::new("goals-data")?;
    let authority_dir = TempDir::new("goals-authority")?;

    let server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;
    let cookie = setup_owner(server.addr, true).await?;

    // Open OPC so goals bind to an anchored owner-scoped OPC project origin.
    let _opc = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({"kind": "inbox", "input": {"type": "open_opc"}}),
    )
    .await?;

    let mut rev: u64 = 2;
    let mut parent: Value = Value::Null;
    let mut last_id: Value = Value::Null;

    let levels = [
        ("g0", 12_u64, 240_u64),
        ("g1", 10_u64, 180_u64),
        ("g2", 8_u64, 120_u64),
        ("g3", 6_u64, 90_u64),
        ("g4", 4_u64, 60_u64),
        ("g5", 2_u64, 30_u64),
    ];

    for (level, max_starts, planned_minutes) in levels {
        let goal_id = personal_cmd_ok(
            server.addr,
            &cookie,
            rev,
            json!({
                "kind": "goal",
                "input": {
                    "type": "propose",
                    "level": level,
                    "parent": parent,
                    "revises": Value::Null,
                    "purpose": format!("Owner-local {level} verified objective"),
                    "criteria": [format!("Document {level} verification evidence")],
                    "effects": ["internal_read"],
                    "max_starts": max_starts,
                    "planned_minutes": planned_minutes,
                }
            }),
        )
        .await?;
        rev += 1;

        let _approved = personal_cmd_l2_approve(
            server.addr,
            &cookie,
            rev,
            json!({
                "kind": "goal",
                "input": {
                    "type": "approve",
                    "id": goal_id,
                    "version": 1,
                }
            }),
        )
        .await?;
        rev += 1;

        parent = json!({"id": goal_id, "version": 1});
        last_id = goal_id;
    }

    // Review leaf G5 against the physically detached Ed25519 + SHA-256 authority anchor.
    let review_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/goal-review",
        &[("Cookie", cookie.as_str())],
        Some(&json!({"id": last_id, "version": 1})),
    )
    .await?;
    assert_eq!(
        review_resp.status,
        200,
        "goal-review: {}",
        review_resp.text()?
    );
    let review = review_resp.json()?;
    assert_eq!(review["read_only"], true);
    assert_eq!(review["trust_state"], "detached_authority_verified");
    assert_eq!(review["execution_authorization_issued"], false);
    assert_eq!(review["observed_state"], "recorded_confirmation");
    assert_eq!(review["report"]["status"], "reviewed_read_only");
    assert_eq!(
        review["report"]["path"]
            .as_array()
            .ok_or("expected path array")?
            .len(),
        6
    );

    let desk = personal_get(server.addr, &cookie).await?;
    assert_eq!(desk["authority_anchor"]["configured"], true);
    assert_eq!(desk["authority_anchor"]["verified"], true);
    assert_eq!(desk["authority_anchor"]["rollback_detected"], false);
    // 1 OPC source registration + 6 G0..G5 approvals = 7 records.
    assert_eq!(desk["authority_anchor"]["sequence"], 7);

    // Admin audit verify reports both Cordon audit and detached authority anchor valid.
    let audit = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/verify",
        &[("Cookie", cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(audit.status, 200);
    let audit_json = audit.json()?;
    assert_eq!(audit_json["cordon_audit"]["valid"], true);
    assert_eq!(audit_json["authority_anchor"]["configured"], true);
    assert_eq!(audit_json["authority_anchor"]["all_valid"], true);
    assert_eq!(audit_json["authority_anchor"]["scope_count"], 1);
    assert_eq!(audit_json["authority_anchor"]["total_records"], 7);

    // Withdraw G5 via L2 consent -> goal review immediately reflects withdrawn_goal.
    let _withdrawn = personal_cmd_l2_approve(
        server.addr,
        &cookie,
        rev,
        json!({
            "kind": "goal",
            "input": {
                "type": "withdraw",
                "id": last_id,
                "version": 1,
            }
        }),
    )
    .await?;

    let post_withdraw = http_req(
        server.addr,
        "POST",
        "/api/personal/goal-review",
        &[("Cookie", cookie.as_str())],
        Some(&json!({"id": last_id, "version": 1})),
    )
    .await?
    .json()?;
    assert_eq!(post_withdraw["trust_state"], "detached_authority_verified");
    assert_eq!(post_withdraw["execution_authorization_issued"], false);
    assert_eq!(post_withdraw["observed_state"], "withdrawn");
    assert_eq!(post_withdraw["report"]["status"], "blocked");
    assert_eq!(post_withdraw["report"]["reason"], "withdrawn_goal");

    Ok(())
}

#[tokio::test]
async fn e2e_v1_inbound_mail_audit_verify_export_openapi_sw_and_headers() -> TestResult {
    let data_dir = TempDir::new("ga-endpoints-data")?;
    let authority_dir = TempDir::new("ga-endpoints-authority")?;

    let server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;
    let owner_cookie = setup_owner(server.addr, false).await?;

    // Register a non-admin member account to test admin-only RBAC guards.
    let invite_resp = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &[("Cookie", owner_cookie.as_str())],
        Some(&json!({"email": "bob@example.com", "role": "member"})),
    )
    .await?;
    assert_eq!(invite_resp.status, 201, "invite: {}", invite_resp.text()?);
    let invite_code = invite_resp.json()?["invite"]["code"]
        .as_str()
        .ok_or("missing invite code")?
        .to_string();
    let bob_reg = http_req(
        server.addr,
        "POST",
        "/api/auth/register",
        &[],
        Some(&json!({
            "invite_code": invite_code,
            "display_name": "Bob Member",
            "email": "bob@example.com",
            "password": format!("pw-{}", Uuid::new_v4()),
        })),
    )
    .await?;
    assert_eq!(bob_reg.status, 201, "bob register: {}", bob_reg.text()?);
    let member_cookie = extract_cookie(&bob_reg)?;

    // 1. POST /api/mail/inbound: unconfigured env + unauthenticated -> 503 Service Unavailable.
    let _unset_guard = EnvVarGuard::remove("WORKDECK_INBOUND_MAIL_TOKEN");
    let unconfigured = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "subject": "Unconfigured attempt",
            "body": "Should fail closed when token is unset.",
        })),
    )
    .await?;
    assert_eq!(unconfigured.status, 503);

    // Owner admin session may deliver test inbound mail even when env token is unset.
    let admin_delivery = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[("Cookie", owner_cookie.as_str())],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "subject": "Admin manual test delivery",
            "body": "Delivered through authenticated admin session.",
            "message_id": "<admin-test-1@example.org>",
        })),
    )
    .await?;
    assert_eq!(
        admin_delivery.status,
        201,
        "admin inbound: {}",
        admin_delivery.text()?
    );
    assert_eq!(admin_delivery.json()?["delivered"], 1);

    // Configure WORKDECK_INBOUND_MAIL_TOKEN and verify 401 without/wrong token, 403 for member,
    // 201 with valid token + Message-ID deduplication + In-Reply-To thread linking.
    let inbound_secret = format!("inbound-token-{}", Uuid::new_v4());
    let _token_guard = EnvVarGuard::set("WORKDECK_INBOUND_MAIL_TOKEN", &inbound_secret);

    let missing_token = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "subject": "Missing token",
            "body": "Should return 401.",
        })),
    )
    .await?;
    assert_eq!(missing_token.status, 401);

    let wrong_token = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[("X-Workdeck-Inbound-Token", "wrong-secret")],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "subject": "Wrong token",
            "body": "Should return 401.",
        })),
    )
    .await?;
    assert_eq!(wrong_token.status, 401);

    let member_no_token = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[("Cookie", member_cookie.as_str())],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "subject": "Member forbidden",
            "body": "Non-admin cookie without token must return 403.",
        })),
    )
    .await?;
    assert_eq!(member_no_token.status, 403);

    let root_msg = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[("X-Workdeck-Inbound-Token", inbound_secret.as_str())],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "cc_addresses": ["bob@example.com"],
            "subject": "Contract review",
            "body": "Please inspect the updated delivery schedule.",
            "message_id": "<thread-root@example.org>",
        })),
    )
    .await?;
    assert_eq!(root_msg.status, 201, "root inbound: {}", root_msg.text()?);
    let root_json = root_msg.json()?;
    assert_eq!(root_json["delivered"], 2);
    let root_thread_id = root_json["messages"][0]["thread_id"]
        .as_str()
        .ok_or("missing thread_id")?
        .to_string();

    // Duplicate Message-ID is deduplicated idempotently.
    let dup_msg = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[("X-Workdeck-Inbound-Token", inbound_secret.as_str())],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "cc_addresses": ["bob@example.com"],
            "subject": "Contract review",
            "body": "Duplicate delivery should be skipped.",
            "message_id": "<thread-root@example.org>",
        })),
    )
    .await?;
    assert_eq!(dup_msg.status, 201);
    assert_eq!(dup_msg.json()?["delivered"], 0);
    assert_eq!(dup_msg.json()?["messages"], json!([]));

    // Reply referencing In-Reply-To links into the existing thread_id.
    let reply_msg = http_req(
        server.addr,
        "POST",
        "/api/mail/inbound",
        &[("X-Workdeck-Inbound-Token", inbound_secret.as_str())],
        Some(&json!({
            "from_address": "partner@example.org",
            "to_addresses": ["alice@example.com"],
            "subject": "Re: Contract review",
            "body": "Following up with final milestone dates.",
            "message_id": "<thread-reply@example.org>",
            "in_reply_to": "<thread-root@example.org>",
        })),
    )
    .await?;
    assert_eq!(reply_msg.status, 201);
    let reply_json = reply_msg.json()?;
    assert_eq!(reply_json["delivered"], 1);
    assert_eq!(reply_json["messages"][0]["thread_id"], root_thread_id);

    // Confirm Alice's inbox contains the delivered messages.
    let inbox = http_req(
        server.addr,
        "GET",
        "/api/mail?folder=inbox",
        &[("Cookie", owner_cookie.as_str())],
        None,
    )
    .await?
    .json()?;
    assert!(inbox["messages"].as_array().ok_or("messages")?.len() >= 3);

    // 2. GET /api/admin/audit/verify (Admin/Owner only).
    let member_verify = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/verify",
        &[("Cookie", member_cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(member_verify.status, 403);

    // Generate at least one personal audit entry so the audit log is non-empty.
    let _ = personal_get(server.addr, &owner_cookie).await?;

    let admin_verify = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/verify",
        &[("Cookie", owner_cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(admin_verify.status, 200);
    let verify_json = admin_verify.json()?;
    assert_eq!(verify_json["server_version"], env!("CARGO_PKG_VERSION"));
    assert!(verify_json["verified_at"].is_string());
    assert_eq!(verify_json["cordon_audit"]["valid"], true);
    assert!(
        verify_json["cordon_audit"]["total_entries"]
            .as_u64()
            .unwrap_or(0)
            >= 1
    );
    assert_eq!(verify_json["authority_anchor"]["configured"], true);
    assert_eq!(verify_json["authority_anchor"]["all_valid"], true);

    // 3. GET /api/admin/audit/export (Admin/Owner only, NDJSON + trailing verification_summary).
    let member_export = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/export",
        &[("Cookie", member_cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(member_export.status, 403);

    let admin_export = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/export",
        &[("Cookie", owner_cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(admin_export.status, 200);
    assert_eq!(
        admin_export.headers.get("content-type").map(String::as_str),
        Some("application/x-ndjson; charset=utf-8")
    );
    assert_eq!(
        admin_export
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"workdeck-audit.ndjson\"")
    );
    let ndjson_text = admin_export.text()?;
    let lines: Vec<&str> = ndjson_text.lines().collect();
    assert!(
        lines.len() >= 2,
        "expected audit entry lines plus summary line"
    );
    let mut parsed_lines = Vec::with_capacity(lines.len());
    for line in &lines {
        parsed_lines.push(serde_json::from_str::<Value>(line)?);
    }
    let last = parsed_lines.last().ok_or("missing summary line")?;
    assert_eq!(last["record_type"], "verification_summary");
    assert_eq!(last["cordon_audit"]["valid"], true);
    assert_eq!(last["authority_anchor"]["configured"], true);
    assert_eq!(last["authority_anchor"]["all_valid"], true);

    // 4. GET /api/openapi.json (OpenAPI 3.1.0 discovery document).
    let openapi_resp = http_req(server.addr, "GET", "/api/openapi.json", &[], None).await?;
    assert_eq!(openapi_resp.status, 200);
    let spec = openapi_resp.json()?;
    assert_eq!(spec["openapi"], "3.1.0");
    assert_eq!(spec["info"]["version"], env!("CARGO_PKG_VERSION"));
    let paths = spec["paths"].as_object().ok_or("expected paths object")?;
    for required_path in [
        "/api/health",
        "/api/version",
        "/api/auth/login",
        "/api/auth/oidc/start",
        "/api/mail/inbound",
        "/api/drive/files",
        "/api/docs",
        "/api/tasks",
        "/api/approvals",
        "/api/calendar/events",
        "/api/panels",
        "/api/infra/domains",
        "/api/personal",
        "/api/personal/source-impact",
        "/api/personal/goal-review",
        "/api/admin/audit/verify",
        "/api/admin/audit/export",
        "/metrics",
        "/api/mcp",
    ] {
        assert!(
            paths.contains_key(required_path),
            "OpenAPI spec missing required path {required_path}"
        );
    }

    // 5. GET /sw.js (PWA Service Worker headers & ETag 304).
    let sw_resp = http_req(server.addr, "GET", "/sw.js", &[], None).await?;
    assert_eq!(sw_resp.status, 200);
    assert_eq!(
        sw_resp.headers.get("content-type").map(String::as_str),
        Some("application/javascript; charset=utf-8")
    );
    assert_eq!(
        sw_resp.headers.get("cache-control").map(String::as_str),
        Some("no-cache")
    );
    assert_eq!(
        sw_resp
            .headers
            .get("service-worker-allowed")
            .map(String::as_str),
        Some("/")
    );
    let sw_etag = sw_resp
        .headers
        .get("etag")
        .ok_or("missing ETag on /sw.js")?
        .clone();
    let sw_304 = http_req(
        server.addr,
        "GET",
        "/sw.js",
        &[("If-None-Match", sw_etag.as_str())],
        None,
    )
    .await?;
    assert_eq!(sw_304.status, 304);

    // 6. Modern Web Guidance security headers + conditional HSTS only over HTTPS.
    assert_eq!(
        sw_resp
            .headers
            .get("cross-origin-opener-policy")
            .map(String::as_str),
        Some("same-origin-allow-popups")
    );
    assert_eq!(
        sw_resp
            .headers
            .get("cross-origin-resource-policy")
            .map(String::as_str),
        Some("same-origin")
    );
    assert_eq!(
        sw_resp
            .headers
            .get("permissions-policy")
            .map(String::as_str),
        Some("camera=(self), microphone=(self), display-capture=(self), geolocation=()")
    );
    assert!(
        !sw_resp.headers.contains_key("strict-transport-security"),
        "HSTS must not be emitted on plain HTTP requests"
    );

    let https_resp = http_req(
        server.addr,
        "GET",
        "/api/health",
        &[("X-Forwarded-Proto", "https")],
        None,
    )
    .await?;
    assert_eq!(https_resp.status, 200);
    assert_eq!(
        https_resp
            .headers
            .get("strict-transport-security")
            .map(String::as_str),
        Some("max-age=31536000; includeSubDomains")
    );

    // 7. POST /api/auth/logout clears session cookie and emits Clear-Site-Data.
    let logout_resp = http_req(
        server.addr,
        "POST",
        "/api/auth/logout",
        &[("Cookie", owner_cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(logout_resp.status, 200);
    assert_eq!(
        logout_resp
            .headers
            .get("clear-site-data")
            .map(String::as_str),
        Some("\"cookies\", \"storage\", \"cache\"")
    );
    assert!(logout_resp
        .headers
        .get("set-cookie")
        .is_some_and(|c| c.contains("Max-Age=0")));

    let after_logout = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/verify",
        &[("Cookie", owner_cookie.as_str())],
        None,
    )
    .await?;
    assert_eq!(after_logout.status, 401);

    Ok(())
}
