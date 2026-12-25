//! Stage 5 End-to-End integration tests:
//! - Loopback-only local oMLX discovery, config persistence, and Zeroizing settings key reader
//! - Full G0 -> G4 detached-authority-verified Personal Assistant run with bounded multi-module context
//! - Cross-module action approval execution (Reminder, Workdeck Doc, Mail Draft, Kanban Task, OPC Cashflow)
//! - Daily Briefing live snapshot + oMLX generation + deterministic offline fallback
//! - Unconfirmed/withdrawn goal rejection (409 Conflict), SSRF rejection (400), and persistence across restart.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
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
        let path = std::env::temp_dir().join(format!("workdeck-stage5-{label}-{}", Uuid::new_v4()));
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

async fn setup_owner(addr: SocketAddr) -> TestResult<String> {
    let resp = http_req(
        addr,
        "POST",
        "/api/auth/setup",
        &[],
        Some(&json!({
            "organization_name": "Example Solo Studio",
            "display_name": "Alice Solo",
            "email": "alice@example.com",
            "password": format!("pw-{}", Uuid::new_v4()),
            "personal": true,
        })),
    )
    .await?;
    assert_eq!(resp.status, 201, "setup failed: {}", resp.text()?);
    extract_cookie(&resp)
}

async fn personal_cmd_ok(
    addr: SocketAddr,
    cookie: &str,
    rev: u64,
    command: Value,
) -> TestResult<Value> {
    let resp = http_req(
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
    .await?;
    assert_eq!(resp.status, 200, "personal command: {}", resp.text()?);
    Ok(resp.json()?["target"].clone())
}

async fn personal_cmd_l2_approve(
    addr: SocketAddr,
    cookie: &str,
    rev: u64,
    command: Value,
) -> TestResult<Value> {
    let resp = http_req(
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
    .await?;
    assert_eq!(resp.status, 202, "expected L2 202: {}", resp.text()?);
    let request_id = resp.json()?["consent"]["requestId"]
        .as_str()
        .ok_or("missing consent requestId")?
        .to_owned();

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
    assert_eq!(confirm.status, 200, "confirm L2: {}", confirm.text()?);
    Ok(confirm.json()?["target"].clone())
}

#[derive(Default)]
struct MockOmlxRecorder {
    auth_headers: Vec<Option<String>>,
    prompts: Vec<String>,
    deal_id_for_cashflow: Option<String>,
}

async fn spawn_mock_omlx(
    recorder: Arc<Mutex<MockOmlxRecorder>>,
) -> TestResult<(SocketAddr, JoinHandle<()>)> {
    let rec_models = Arc::clone(&recorder);
    let rec_chat = Arc::clone(&recorder);

    let app = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let rec = Arc::clone(&rec_models);
                async move {
                    if let Ok(mut guard) = rec.lock() {
                        guard.auth_headers.push(
                            headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(ToOwned::to_owned),
                        );
                    }
                    Json(json!({
                        "object": "list",
                        "data": [
                            { "id": "qwen3-8b-mlx-4bit", "object": "model" },
                            { "id": "deepseek-r1-local", "object": "model" }
                        ]
                    }))
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let rec = Arc::clone(&rec_chat);
                async move {
                    let user_content = body["messages"][1]["content"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let deal_id = {
                        let Ok(mut guard) = rec.lock() else {
                            return Json(json!({ "choices": [] }));
                        };
                        guard.auth_headers.push(
                            headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(ToOwned::to_owned),
                        );
                        guard.prompts.push(user_content.clone());
                        guard.deal_id_for_cashflow.clone()
                    };

                    if user_content.contains("briefing") {
                        return Json(json!({
                            "id": "chatcmpl-briefing-1",
                            "model": "qwen3-8b-mlx-4bit",
                            "choices": [{
                                "index": 0,
                                "message": {
                                    "role": "assistant",
                                    "content": "# Morning Briefing (oMLX)\n\n## Top Priorities\n- Close Example Robotics firmware audit milestone.\n- Verify CNY 2000.00 deposit receipt."
                                }
                            }],
                            "usage": {
                                "prompt_tokens": 110,
                                "completion_tokens": 45
                            }
                        }));
                    }

                    let due_at = (Utc::now() + Duration::hours(6)).to_rfc3339();
                    let deliverable = json!({
                        "title": "Example Robotics Proposal & Deposit Plan",
                        "summary": "Prepared contract deliverables memo, scheduled client follow-up, and staged initial CNY 2000.00 deposit recording.",
                        "markdown_body": "# Example Robotics Proposal & Deposit Plan\n\n## Scope\n- Deliver embedded edge firmware audit.\n\n## Payment Terms\n- 40% deposit (CNY 2000.00) on kickoff.",
                        "key_points": [
                            "Confirmed G4 goal boundary honored",
                            "Deposit covers 40% of CNY 5000.00 deal"
                        ],
                        "open_questions": [
                            "Confirm target hardware revision with client before shipment"
                        ],
                        "proposed_actions": [
                            {
                                "summary": "Set follow-up reminder for Example Robotics kickoff",
                                "action": {
                                    "kind": "create_reminder",
                                    "title": "Follow up with Example Robotics on kickoff",
                                    "due_at": due_at,
                                    "recurrence": "once"
                                }
                            },
                            {
                                "summary": "Save proposal memo to Workdeck Docs",
                                "action": {
                                    "kind": "save_doc",
                                    "title": "Example Robotics Proposal Memo",
                                    "markdown": "# Example Robotics Proposal Memo\n\n## Deliverables\n\n- [ ] Firmware audit report\n- [ ] Hardware test bench signoff"
                                }
                            },
                            {
                                "summary": "Record 40% client deposit (CNY 2000.00)",
                                "action": {
                                    "kind": "record_opc_cashflow",
                                    "entry_kind": "revenue",
                                    "category": "client_payment",
                                    "amount_minor": 200000,
                                    "currency": "CNY",
                                    "deal_id": deal_id,
                                    "memo": "40% kickoff deposit from Example Robotics"
                                }
                            }
                        ]
                    });

                    // Wrap in ```json ... ``` fence to verify fence stripping end-to-end.
                    let fenced = format!("```json\n{}\n```", deliverable);
                    Json(json!({
                        "id": "chatcmpl-assistant-1",
                        "model": "qwen3-8b-mlx-4bit",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": fenced
                            }
                        }],
                        "usage": {
                            "prompt_tokens": 180,
                            "completion_tokens": 95
                        }
                    }))
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, handle))
}

#[tokio::test]
async fn e2e_stage5_full_omlx_assistant_goal_chain_actions_briefing_and_fallback() -> TestResult {
    let data_dir = TempDir::new("data")?;
    let authority_dir = TempDir::new("authority")?;
    let omlx_dir = TempDir::new("omlx-settings")?;

    // Write local oMLX settings.json with an ephemeral API key (never returned/stored in snapshot).
    let ephemeral_key = format!("omlx-local-{}", Uuid::new_v4());
    let settings_file = omlx_dir.path().join("settings.json");
    std::fs::write(
        &settings_file,
        serde_json::to_vec(&json!({
            "auth": { "api_key": ephemeral_key }
        }))?,
    )?;

    let recorder = Arc::new(Mutex::new(MockOmlxRecorder::default()));
    let (mock_addr, mock_handle) = spawn_mock_omlx(Arc::clone(&recorder)).await?;
    let mock_base_url = format!("http://{mock_addr}");

    let server = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    // 1. SSRF / non-loopback rejection on discover & config.
    let bad_discover = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &auth_hdr,
        Some(&json!({ "base_url": "https://api.example.com" })),
    )
    .await?;
    assert_eq!(bad_discover.status, 400);

    let bad_cfg = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/config",
        &auth_hdr,
        Some(&json!({
            "enabled": true,
            "base_url": "http://198.51.100.10:8000",
            "model": "qwen3-8b-mlx-4bit",
            "max_tokens": 1024,
            "temperature_pct": 20
        })),
    )
    .await?;
    assert_eq!(bad_cfg.status, 400);

    // 1b. Discover & configure loopback mock oMLX with settings_path.
    let discover_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &auth_hdr,
        Some(&json!({
            "base_url": mock_base_url,
            "settings_path": settings_file.to_string_lossy(),
        })),
    )
    .await?;
    assert_eq!(discover_resp.status, 200, "{}", discover_resp.text()?);
    let discovered = discover_resp.json()?;
    assert_eq!(discovered["reachable"], true);
    assert_eq!(discovered["settings_file_found"], true);
    assert_eq!(discovered["selected_model"], "qwen3-8b-mlx-4bit");
    assert!(!discover_resp.text()?.contains(&ephemeral_key));

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/config",
        &auth_hdr,
        Some(&json!({
            "enabled": true,
            "base_url": mock_base_url,
            "model": "qwen3-8b-mlx-4bit",
            "max_tokens": 1024,
            "temperature_pct": 20,
            "settings_path": settings_file.to_string_lossy(),
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200, "{}", cfg_resp.text()?);
    assert!(!cfg_resp.text()?.contains(&ephemeral_key));

    // 2. Open OPC project, capture inbox note, save a mail draft/inbox mail, create OPC Deal (CNY 5000.00),
    //    and confirm full G0 -> G4 goal chain anchored in detached authority dir!
    let _opc = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;
    let note_id = personal_cmd_ok(
        server.addr,
        &cookie,
        2,
        json!({
            "kind": "inbox",
            "input": {
                "type": "capture",
                "text": "Client Example Robotics requested 40% kickoff deposit invoice today.",
                "opc": true
            }
        }),
    )
    .await?;

    // Send a self-addressed internal mail so mail_ids context is also verified end-to-end.
    let mail_resp = http_req(
        server.addr,
        "POST",
        "/api/mail/send",
        &auth_hdr,
        Some(&json!({
            "to": ["alice@example.com"],
            "subject": "Re: Example Robotics Kickoff Schedule",
            "body": "Confirming firmware audit milestone schedule for Q1."
        })),
    )
    .await?;
    assert_eq!(mail_resp.status, 201, "send mail: {}", mail_resp.text()?);
    let mail_id = mail_resp.json()?["message"]["id"]
        .as_str()
        .ok_or("missing mail id")?
        .to_owned();

    // Confirm full G0 -> G1 -> G2 -> G3 -> G4 -> G5 goal chain with L2 owner approvals
    // so workgraph_schema::goal_chain::inspect_chain yields ReviewedReadOnly against
    // the physically detached Ed25519 + SHA-256 authority anchor.
    let mut rev: u64 = 3;
    let mut parent: Value = Value::Null;
    let mut g4_id = String::new();
    let mut g5_id = String::new();
    for (level, max_starts, planned_minutes) in [
        ("g0", 12_u64, 240_u64),
        ("g1", 10_u64, 180_u64),
        ("g2", 8_u64, 120_u64),
        ("g3", 6_u64, 90_u64),
        ("g4", 4_u64, 60_u64),
        ("g5", 2_u64, 30_u64),
    ] {
        let gid = personal_cmd_ok(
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
                    "purpose": format!("Stage 5 {level} verified consulting goal"),
                    "criteria": [format!("Verify {level} deliverable evidence")],
                    "effects": ["internal_read"],
                    "max_starts": max_starts,
                    "planned_minutes": planned_minutes
                }
            }),
        )
        .await?;
        rev += 1;

        let _ = personal_cmd_l2_approve(
            server.addr,
            &cookie,
            rev,
            json!({
                "kind": "goal",
                "input": { "type": "approve", "id": gid, "version": 1 }
            }),
        )
        .await?;
        rev += 1;

        let gid_str = gid.as_str().ok_or("goal id not str")?.to_owned();
        if level == "g4" {
            g4_id = gid_str.clone();
        }
        if level == "g5" {
            g5_id = gid_str;
        }
        parent = json!({ "id": gid, "version": 1 });
    }

    // Create OPC Deal (CNY 5000.00 = 500_000 minor) linked to confirmed G5 goal.
    let deal_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/opc/deals",
        &auth_hdr,
        Some(&json!({
            "client_name": "Example Robotics",
            "project_title": "Edge Firmware Security Audit",
            "stage": "active",
            "quoted_minor": 500000,
            "paid_minor": 0,
            "currency": "CNY",
            "next_followup_at": (Utc::now() - Duration::hours(1)).to_rfc3339(),
            "notes": "40% kickoff deposit, 60% final delivery",
            "linked_goal_key": { "id": g5_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(deal_resp.status, 201, "create deal: {}", deal_resp.text()?);
    let deal = deal_resp.json()?;
    let deal_id = deal["id"].as_str().ok_or("missing deal id")?.to_owned();

    if let Ok(mut guard) = recorder.lock() {
        guard.deal_id_for_cashflow = Some(deal_id.clone());
    }

    // Fail-closed check: under a detached authority anchor, binding to an incomplete
    // G0..G4 chain (missing G5 leaf) returns 409 Conflict because inspect_chain is not ReviewedReadOnly.
    let incomplete_goal_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "opc_deal_proposal",
            "instruction": "Should reject incomplete G4 goal under detached anchor",
            "goal_key": { "id": g4_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(incomplete_goal_resp.status, 409);

    // 3. Call POST /api/personal/assistant/run bound to confirmed G5 (full G0..G5 chain) + note + mail + deal.
    let run_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "opc_deal_proposal",
            "instruction": "Draft proposal memo, follow-up reminder, and record 40% deposit for Example Robotics",
            "context_refs": {
                "note_ids": [note_id],
                "mail_ids": [mail_id],
                "deal_ids": [deal_id]
            },
            "goal_key": { "id": g5_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(run_resp.status, 200, "assistant run: {}", run_resp.text()?);
    let run = run_resp.json()?;
    assert_eq!(run["goal_verified"], true);
    assert_eq!(run["fallback_deterministic"], false);
    assert_eq!(run["model"], "qwen3-8b-mlx-4bit");
    assert_eq!(run["prompt_tokens"], 180);
    assert_eq!(run["completion_tokens"], 95);
    let run_id = run["id"].as_str().ok_or("missing run id")?.to_owned();
    let actions = run["proposed_actions"]
        .as_array()
        .ok_or("proposed_actions not array")?;
    assert_eq!(actions.len(), 3);
    assert_eq!(actions[0]["risk_tier"], "L1");
    assert_eq!(actions[1]["risk_tier"], "L2");
    assert_eq!(actions[2]["risk_tier"], "L2");
    assert!(actions.iter().all(|a| a["status"] == "pending"));

    // Verify mock oMLX received Authorization header from settings.json AND attached context.
    {
        let guard = recorder.lock().map_err(|_| "lock poisoned")?;
        let expected_auth = format!("Bearer {ephemeral_key}");
        assert!(guard
            .auth_headers
            .iter()
            .any(|h| h.as_deref() == Some(expected_auth.as_str())));
        let last_prompt = guard.prompts.last().ok_or("missing prompt")?;
        assert!(last_prompt.contains("Client Example Robotics requested 40% kickoff deposit"));
        assert!(last_prompt.contains("Re: Example Robotics Kickoff Schedule"));
        assert!(last_prompt.contains("Edge Firmware Security Audit"));
    }

    // 4. Approve all 3 proposed actions via POST /api/personal/assistant/action.
    for action in actions {
        let action_id = action["id"].as_str().ok_or("missing action id")?;
        let approve_resp = http_req(
            server.addr,
            "POST",
            "/api/personal/assistant/action",
            &auth_hdr,
            Some(&json!({
                "run_id": run_id,
                "action_id": action_id,
                "approve": true
            })),
        )
        .await?;
        assert_eq!(
            approve_resp.status,
            200,
            "approve action: {}",
            approve_resp.text()?
        );
        let decided = approve_resp.json()?;
        assert_eq!(decided["status"], "approved");
        assert!(decided["receipt_ref"].as_str().is_some());
    }

    // Re-approving an already decided action returns 409 Conflict.
    let dup_approve = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/action",
        &auth_hdr,
        Some(&json!({
            "run_id": run_id,
            "action_id": actions[0]["id"],
            "approve": true
        })),
    )
    .await?;
    assert_eq!(dup_approve.status, 409);

    // Verify Workdeck Doc actually exists via GET /api/docs and Personal Notes space created.
    let docs_resp = http_req(server.addr, "GET", "/api/docs", &auth_hdr, None).await?;
    assert_eq!(docs_resp.status, 200);
    let docs_json = docs_resp.json()?;
    assert!(docs_json["documents"]
        .as_array()
        .ok_or("documents array")?
        .iter()
        .any(|d| d["title"] == "Example Robotics Proposal Memo"));

    let spaces_resp = http_req(server.addr, "GET", "/api/docs/spaces", &auth_hdr, None).await?;
    assert_eq!(spaces_resp.status, 200);
    assert!(spaces_resp.json()?["spaces"]
        .as_array()
        .ok_or("spaces array")?
        .iter()
        .any(|s| s["name"] == "Personal Notes"));

    // Verify OPC Cashflow updated Deal paid_minor & GET /api/personal/opc/summary reports chain valid & 275 tokens.
    let summary_resp = http_req(
        server.addr,
        "GET",
        "/api/personal/opc/summary",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(summary_resp.status, 200);
    let summary = summary_resp.json()?;
    assert_eq!(summary["cashflow_chain_valid"], true);
    assert_eq!(summary["cashflow_entries"], 1);
    assert_eq!(summary["omlx_runs_total"], 1);
    assert_eq!(summary["omlx_tokens_total"], 275);
    assert_eq!(summary["totals_by_currency"][0]["currency"], "CNY");
    assert_eq!(summary["totals_by_currency"][0]["revenue_minor"], 200000);
    assert_eq!(summary["totals_by_currency"][0]["receivable_minor"], 300000);

    // Verify GET /api/personal reflects updated deal paid_minor, reminder, opc_summary, briefing_stats, and NEVER leaks API key!
    let personal_resp = http_req(server.addr, "GET", "/api/personal", &auth_hdr, None).await?;
    assert_eq!(personal_resp.status, 200);
    assert!(!personal_resp.text()?.contains(&ephemeral_key));
    let personal_json = personal_resp.json()?;
    assert_eq!(personal_json["desk"]["deals"][0]["paid_minor"], 200000);
    assert_eq!(
        personal_json["desk"]["reminders"][0]["title"],
        "Follow up with Example Robotics on kickoff"
    );
    assert_eq!(personal_json["opc_summary"]["cashflow_chain_valid"], true);
    assert_eq!(personal_json["opc_summary"]["omlx_tokens_total"], 275);
    assert_eq!(personal_json["briefing_stats"]["open_opc_deals"], 1);

    // 5. Generate & inspect Daily Briefing (live oMLX synthesis).
    let gen_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/briefing/generate",
        &auth_hdr,
        Some(&json!({ "mode": "morning" })),
    )
    .await?;
    assert_eq!(
        gen_resp.status,
        200,
        "generate briefing: {}",
        gen_resp.text()?
    );
    let generated_briefing = gen_resp.json()?;
    assert_eq!(generated_briefing["mode"], "morning");
    assert_eq!(generated_briefing["generated_by"], "omlx:qwen3-8b-mlx-4bit");
    assert!(generated_briefing["markdown"]
        .as_str()
        .unwrap_or("")
        .contains("Morning Briefing (oMLX)"));

    let briefing_get = http_req(
        server.addr,
        "GET",
        "/api/personal/briefing",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(briefing_get.status, 200);
    let briefing_view = briefing_get.json()?;
    assert_eq!(briefing_view["stats"]["open_opc_deals"], 1);
    assert_eq!(
        briefing_view["open_deals"].as_array().ok_or("deals")?.len(),
        1
    );
    assert_eq!(
        briefing_view["recent_briefings"]
            .as_array()
            .ok_or("briefings")?
            .len(),
        1
    );
    assert_eq!(briefing_view["opc_summary"]["omlx_tokens_total"], 275);

    // Verify Cordon SHA-256 audit chain + detached authority anchor remain valid after all Stage 5 operations!
    let audit_resp = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/verify",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(audit_resp.status, 200);
    let audit_json = audit_resp.json()?;
    assert_eq!(audit_json["cordon_audit"]["valid"], true);
    assert_eq!(audit_json["authority_anchor"]["configured"], true);
    assert_eq!(audit_json["authority_anchor"]["all_valid"], true);

    // 6. Test honest offline graceful fallback when oMLX points to an unreachable loopback port.
    let closed_listener = TcpListener::bind("127.0.0.1:0").await?;
    let dead_port = closed_listener.local_addr()?.port();
    drop(closed_listener);

    let dead_cfg = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/config",
        &auth_hdr,
        Some(&json!({
            "enabled": true,
            "base_url": format!("http://127.0.0.1:{dead_port}"),
            "model": "",
            "max_tokens": 1024,
            "temperature_pct": 20
        })),
    )
    .await?;
    assert_eq!(dead_cfg.status, 200);

    let offline_run_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "research_memo",
            "instruction": "Summarize offline status for Example Robotics",
            "context_refs": { "note_ids": [note_id], "deal_ids": [deal_id] }
        })),
    )
    .await?;
    assert_eq!(
        offline_run_resp.status,
        200,
        "offline fallback must return 200 OK: {}",
        offline_run_resp.text()?
    );
    let offline_run = offline_run_resp.json()?;
    assert_eq!(offline_run["fallback_deterministic"], true);
    assert_eq!(offline_run["model"], "deterministic-fallback");
    assert_eq!(offline_run["prompt_tokens"], 0);
    assert_eq!(offline_run["completion_tokens"], 0);
    assert!(offline_run["open_questions"]
        .as_array()
        .ok_or("open_questions")?
        .iter()
        .any(|q| q.as_str().unwrap_or("").contains("unreachable")));
    assert_eq!(
        offline_run["proposed_actions"]
            .as_array()
            .ok_or("offline proposed_actions")?
            .len(),
        1
    );

    // Offline briefing fallback produces deterministic briefing cleanly.
    let offline_brief = http_req(
        server.addr,
        "POST",
        "/api/personal/briefing/generate",
        &auth_hdr,
        Some(&json!({ "mode": "evening" })),
    )
    .await?;
    assert_eq!(offline_brief.status, 200);
    let offline_brief_json = offline_brief.json()?;
    assert_eq!(offline_brief_json["generated_by"], "deterministic");
    assert_eq!(offline_brief_json["mode"], "evening");

    // Persistence across server restart (and confirm on-disk snapshot never stores API key!).
    let snapshot_text = std::fs::read_to_string(data_dir.path().join("state.json"))?;
    assert!(!snapshot_text.contains(&ephemeral_key));
    drop(server);

    let restarted = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let persisted_summary = http_req(
        restarted.addr,
        "GET",
        "/api/personal/opc/summary",
        &auth_hdr,
        None,
    )
    .await?
    .json()?;
    assert_eq!(persisted_summary["cashflow_chain_valid"], true);
    assert_eq!(persisted_summary["omlx_runs_total"], 2);
    assert_eq!(persisted_summary["omlx_tokens_total"], 275);

    mock_handle.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_stage5_mail_draft_task_reject_reminders_deals_goal_conflict_and_openapi() -> TestResult
{
    let data_dir = TempDir::new("data-2")?;
    let authority_dir = TempDir::new("authority-2")?;

    // Mock oMLX returning CreateMailDraft + CreateKanbanTask + CreateReminder proposals.
    let mock_app = Router::new()
        .route(
            "/v1/models",
            get(|| async { Json(json!({ "data": [{ "id": "local-draft-model" }] })) }),
        )
        .route(
            "/v1/chat/completions",
            post(|| async {
                let due_at = (Utc::now() + Duration::hours(2)).to_rfc3339();
                Json(json!({
                    "model": "local-draft-model",
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": json!({
                                "title": "Follow-up Actions",
                                "summary": "Drafted reply email and created follow-up task.",
                                "markdown_body": "# Follow-up Actions\n\nAll items queued for approval.",
                                "key_points": ["Draft only, never auto-sent"],
                                "open_questions": [],
                                "proposed_actions": [
                                    {
                                        "summary": "Save client reply as Draft",
                                        "action": {
                                            "kind": "create_mail_draft",
                                            "to": ["client@example.org"],
                                            "subject": "Re: Hardware Quote",
                                            "body": "Thank you for confirming the schedule."
                                        }
                                    },
                                    {
                                        "summary": "Create high-priority Kanban task",
                                        "action": {
                                            "kind": "create_kanban_task",
                                            "title": "Prepare hardware BOM shipment checklist",
                                            "description": "Verify all ESD bags and serial labels.",
                                            "priority": "high",
                                            "due_date": "2026-12-30"
                                        }
                                    },
                                    {
                                        "summary": "Optional reminder to reject",
                                        "action": {
                                            "kind": "create_reminder",
                                            "title": "Unused reminder",
                                            "due_at": due_at,
                                            "recurrence": "once"
                                        }
                                    }
                                ]
                            }).to_string()
                        }
                    }],
                    "usage": { "prompt_tokens": 50, "completion_tokens": 70 }
                }))
            }),
        );
    let mock_listener = TcpListener::bind("127.0.0.1:0").await?;
    let mock_addr = mock_listener.local_addr()?;
    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_app).await;
    });

    let server = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    // Configure mock oMLX (no API key / settings file required on loopback!).
    let cfg = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/config",
        &auth_hdr,
        Some(&json!({
            "enabled": true,
            "base_url": format!("http://{mock_addr}"),
            "model": "",
            "max_tokens": 1024,
            "temperature_pct": 15
        })),
    )
    .await?;
    assert_eq!(cfg.status, 200);

    // Propose an UNCONFIRMED G0 goal -> binding assistant run to it MUST fail with 409 Conflict!
    let _opc = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;
    let pending_g0 = personal_cmd_ok(
        server.addr,
        &cookie,
        2,
        json!({
            "kind": "goal",
            "input": {
                "type": "propose",
                "level": "g0",
                "parent": Value::Null,
                "revises": Value::Null,
                "purpose": "Unconfirmed G0 goal",
                "criteria": ["Must be approved first"],
                "effects": ["internal_read"],
                "max_starts": 4,
                "planned_minutes": 30
            }
        }),
    )
    .await?;

    let unconfirmed_run = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "email_reply",
            "instruction": "Draft reply",
            "goal_key": { "id": pending_g0, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(unconfirmed_run.status, 409);

    // Run without goal_key -> auto-discovers model, returns 3 proposals.
    let run_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "email_reply",
            "instruction": "Draft reply and create BOM task"
        })),
    )
    .await?;
    assert_eq!(run_resp.status, 200, "{}", run_resp.text()?);
    let run = run_resp.json()?;
    assert_eq!(run["model"], "local-draft-model");
    let run_id = run["id"].as_str().ok_or("run_id")?;
    let actions = run["proposed_actions"].as_array().ok_or("actions")?;
    assert_eq!(actions.len(), 3);

    // Approve MailDraft (strictly saved in Drafts, never Sent!).
    let approve_mail = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/action",
        &auth_hdr,
        Some(&json!({ "run_id": run_id, "action_id": actions[0]["id"], "approve": true })),
    )
    .await?;
    assert_eq!(approve_mail.status, 200);
    assert_eq!(approve_mail.json()?["status"], "approved");

    let drafts_resp = http_req(
        server.addr,
        "GET",
        "/api/mail?folder=drafts",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(drafts_resp.status, 200);
    let drafts = drafts_resp.json()?;
    assert!(drafts["messages"]
        .as_array()
        .ok_or("drafts")?
        .iter()
        .any(|m| m["subject"] == "Re: Hardware Quote" && m["folder"] == "drafts"));

    let sent_resp = http_req(server.addr, "GET", "/api/mail?folder=sent", &auth_hdr, None).await?;
    assert_eq!(sent_resp.status, 200);
    assert!(sent_resp.json()?["messages"]
        .as_array()
        .ok_or("sent")?
        .is_empty());

    // Approve KanbanTask -> task appears in GET /api/tasks!
    let approve_task = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/action",
        &auth_hdr,
        Some(&json!({ "run_id": run_id, "action_id": actions[1]["id"], "approve": true })),
    )
    .await?;
    assert_eq!(approve_task.status, 200);
    assert_eq!(approve_task.json()?["status"], "approved");

    let tasks_resp = http_req(server.addr, "GET", "/api/tasks", &auth_hdr, None).await?;
    assert_eq!(tasks_resp.status, 200);
    assert!(tasks_resp.json()?["tasks"]
        .as_array()
        .ok_or("tasks")?
        .iter()
        .any(
            |t| t["title"] == "Prepare hardware BOM shipment checklist" && t["priority"] == "high"
        ));

    // Reject 3rd action -> status becomes "rejected" and no reminder is created.
    let reject_rem = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/action",
        &auth_hdr,
        Some(&json!({ "run_id": run_id, "action_id": actions[2]["id"], "approve": false })),
    )
    .await?;
    assert_eq!(reject_rem.status, 200);
    assert_eq!(reject_rem.json()?["status"], "rejected");

    // Direct Reminder CRUD + Snooze + Daily recurring completion.
    let t0 = Utc::now() + Duration::hours(1);
    let rem_create = http_req(
        server.addr,
        "POST",
        "/api/personal/reminders",
        &auth_hdr,
        Some(&json!({
            "title": "Daily standup check",
            "notes": "Review overnight logs",
            "due_at": t0.to_rfc3339(),
            "recurrence": "daily"
        })),
    )
    .await?;
    assert_eq!(rem_create.status, 201);
    let rem_id = rem_create.json()?["id"]
        .as_str()
        .ok_or("rem_id")?
        .to_owned();

    let rem_snooze = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/reminders/{rem_id}"),
        &auth_hdr,
        Some(&json!({ "snooze_minutes": 30 })),
    )
    .await?;
    assert_eq!(rem_snooze.status, 200);
    let snoozed = rem_snooze.json()?;
    assert_eq!(snoozed["status"], "snoozed");
    assert!(snoozed["snoozed_until"].is_string());

    let rem_done = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/reminders/{rem_id}"),
        &auth_hdr,
        Some(&json!({ "status": "done" })),
    )
    .await?;
    assert_eq!(rem_done.status, 200);
    assert_eq!(rem_done.json()?["status"], "pending"); // Daily recurrence auto-advances!

    // Direct OPC Deal create/update + Cashflow record.
    let deal_create = http_req(
        server.addr,
        "POST",
        "/api/personal/opc/deals",
        &auth_hdr,
        Some(&json!({
            "client_name": "Example Labs",
            "project_title": "Calibration Retainer",
            "stage": "proposal",
            "quoted_minor": 100000,
            "currency": "USD"
        })),
    )
    .await?;
    assert_eq!(deal_create.status, 201);
    let deal_id = deal_create.json()?["id"]
        .as_str()
        .ok_or("deal_id")?
        .to_owned();

    let deal_patch = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/opc/deals/{deal_id}"),
        &auth_hdr,
        Some(&json!({ "stage": "active" })),
    )
    .await?;
    assert_eq!(deal_patch.status, 200);
    assert_eq!(deal_patch.json()?["stage"], "active");

    let cf_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/opc/cashflow",
        &auth_hdr,
        Some(&json!({
            "kind": "revenue",
            "category": "client_payment",
            "amount_minor": 100000,
            "currency": "USD",
            "deal_id": deal_id,
            "memo": "Full retainer payment"
        })),
    )
    .await?;
    assert_eq!(cf_resp.status, 201);
    assert_eq!(cf_resp.json()?["sequence"], 1);

    // OpenAPI 3.1.0 advertises all Stage 5 and Unified Settings endpoints.
    let openapi = http_req(server.addr, "GET", "/api/openapi.json", &[], None)
        .await?
        .json()?;
    let paths = openapi["paths"].as_object().ok_or("openapi paths")?;
    for p in [
        "/api/settings",
        "/api/settings/personal",
        "/api/settings/org-defaults",
        "/api/personal/omlx/discover",
        "/api/personal/omlx/config",
        "/api/personal/assistant/run",
        "/api/personal/assistant/action",
        "/api/personal/briefing",
        "/api/personal/briefing/generate",
        "/api/personal/reminders",
        "/api/personal/reminders/{id}",
        "/api/personal/opc/deals",
        "/api/personal/opc/deals/{id}",
        "/api/personal/opc/cashflow",
        "/api/personal/opc/summary",
    ] {
        assert!(paths.contains_key(p), "missing OpenAPI path {p}");
    }

    mock_task.abort();
    Ok(())
}

#[derive(Default)]
struct CaptureProviderRecorder {
    model_auth_headers: Vec<Option<String>>,
    chat_auth_headers: Vec<Option<String>>,
    chat_bodies: Vec<Value>,
}

async fn spawn_capturing_provider(
    recorder: Arc<Mutex<CaptureProviderRecorder>>,
    model_id: &'static str,
    required_bearer: Option<String>,
) -> TestResult<(SocketAddr, JoinHandle<()>)> {
    let rec_models = Arc::clone(&recorder);
    let rec_chat = Arc::clone(&recorder);
    let req_bearer_models = required_bearer.clone();
    let req_bearer_chat = required_bearer;

    let app = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let rec = Arc::clone(&rec_models);
                let expected = req_bearer_models.clone();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(ToOwned::to_owned);
                    if let Ok(mut guard) = rec.lock() {
                        guard.model_auth_headers.push(auth.clone());
                    }
                    if let Some(ref want) = expected {
                        if auth.as_deref() != Some(want.as_str()) {
                            return (
                                axum::http::StatusCode::UNAUTHORIZED,
                                Json(json!({ "error": "unauthorized" })),
                            );
                        }
                    }
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({
                            "object": "list",
                            "data": [{ "id": model_id, "object": "model" }]
                        })),
                    )
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let rec = Arc::clone(&rec_chat);
                let expected = req_bearer_chat.clone();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(ToOwned::to_owned);
                    if let Ok(mut guard) = rec.lock() {
                        guard.chat_auth_headers.push(auth.clone());
                        guard.chat_bodies.push(body.clone());
                    }
                    if let Some(ref want) = expected {
                        if auth.as_deref() != Some(want.as_str()) {
                            return (
                                axum::http::StatusCode::UNAUTHORIZED,
                                Json(json!({ "error": "unauthorized" })),
                            );
                        }
                    }
                    let user_content = body["messages"][1]["content"].as_str().unwrap_or("");
                    let content = if user_content.contains("briefing") {
                        format!("# Daily Briefing ({model_id})\n\n- All priorities captured.")
                    } else {
                        json!({
                            "title": format!("Synthesis from {model_id}"),
                            "summary": "Verified multi-provider completion.",
                            "markdown_body": "# Verified Output\n\nProvider responded cleanly.",
                            "key_points": ["Default parameters honored"],
                            "open_questions": [],
                            "proposed_actions": []
                        })
                        .to_string()
                    };
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({
                            "id": "chatcmpl-capture-1",
                            "model": model_id,
                            "choices": [{
                                "index": 0,
                                "message": {
                                    "role": "assistant",
                                    "content": content
                                }
                            }],
                            "usage": {
                                "prompt_tokens": 42,
                                "completion_tokens": 24
                            }
                        })),
                    )
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, handle))
}

#[tokio::test]
async fn e2e_settings_default_follow_params_openai_compatible_and_preferences() -> TestResult {
    let data_dir = TempDir::new("settings-data")?;
    let authority_dir = TempDir::new("settings-auth")?;

    let recorder = Arc::new(Mutex::new(CaptureProviderRecorder::default()));
    let (mock_addr, mock_handle) =
        spawn_capturing_provider(Arc::clone(&recorder), "qwen3-capture", None).await?;

    let server = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    // Verify embedded /settings.js asset is served cleanly.
    let settings_js = http_req(server.addr, "GET", "/settings.js", &[], None).await?;
    assert_eq!(settings_js.status, 200);
    assert!(settings_js
        .headers
        .get("content-type")
        .is_some_and(|v| v.contains("javascript")));
    assert!(settings_js.text()?.contains("createSettingsCenter"));

    // (a) Default LocalOmlx omits BOTH "max_tokens" and "temperature" from /v1/chat/completions JSON!
    let save_default_local = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "provider_name": "oMLX",
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-capture"
            }
        })),
    )
    .await?;
    assert_eq!(
        save_default_local.status,
        200,
        "save default local: {}",
        save_default_local.text()?
    );
    let settings_a = save_default_local.json()?;
    assert_eq!(settings_a["model"]["follow_provider_defaults"], true);
    assert!(settings_a["model"].get("max_tokens").is_none());
    assert!(settings_a["model"].get("temperature_pct").is_none());
    assert_eq!(settings_a["effective_model"]["source"], "personal");
    assert_eq!(
        settings_a["effective_model"]["follow_provider_defaults"],
        true
    );
    assert_eq!(settings_a["authority_anchor"]["active"], true);
    assert_eq!(settings_a["authority_anchor"]["detached"], true);
    assert!(settings_a["authority_anchor"]["path"].is_string());

    let run_a = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "custom",
            "instruction": "Verify omitted default inference parameters"
        })),
    )
    .await?;
    assert_eq!(run_a.status, 200, "run_a: {}", run_a.text()?);
    assert_eq!(run_a.json()?["fallback_deterministic"], false);

    {
        let guard = recorder.lock().map_err(|_| "lock poisoned")?;
        let captured = guard.chat_bodies.last().ok_or("missing chat body a")?;
        assert!(
            captured.get("max_tokens").is_none(),
            "max_tokens MUST be omitted when None, got: {captured}"
        );
        assert!(
            captured.get("temperature").is_none(),
            "temperature MUST be omitted when None, got: {captured}"
        );
    }

    // (b) Explicit override (max_tokens: 512, temperature_pct: 35) sends "max_tokens": 512 and "temperature" (~0.35).
    let save_override = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "provider_name": "oMLX",
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-capture",
                "max_tokens": 512,
                "temperature_pct": 35
            }
        })),
    )
    .await?;
    assert_eq!(save_override.status, 200, "{}", save_override.text()?);
    let settings_b = save_override.json()?;
    assert_eq!(settings_b["model"]["follow_provider_defaults"], false);
    assert_eq!(settings_b["model"]["max_tokens"], 512);
    assert_eq!(settings_b["model"]["temperature_pct"], 35);

    let run_b = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "custom",
            "instruction": "Verify explicit max_tokens and temperature override"
        })),
    )
    .await?;
    assert_eq!(run_b.status, 200, "run_b: {}", run_b.text()?);
    assert_eq!(run_b.json()?["fallback_deterministic"], false);

    {
        let guard = recorder.lock().map_err(|_| "lock poisoned")?;
        let captured = guard.chat_bodies.last().ok_or("missing chat body b")?;
        assert_eq!(captured["max_tokens"], 512);
        let temp = captured["temperature"]
            .as_f64()
            .ok_or("missing temperature number")?;
        assert!((temp - 0.35).abs() < 1e-6, "unexpected temperature: {temp}");
    }

    // (c) OpenAiCompatible (loopback mock server with /v1 suffix):
    //     - SSRF rejection on metadata & remote plain HTTP URLs.
    let bad_ssrf = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &auth_hdr,
        Some(&json!({
            "provider_mode": "openai_compatible",
            "base_url": "https://169.254.169.254/v1"
        })),
    )
    .await?;
    assert_eq!(bad_ssrf.status, 400);

    let personal_secret = format!("sk-ephemeral-personal-{}", Uuid::new_v4());
    let expected_bearer = format!("Bearer {personal_secret}");
    let openai_base = format!("http://{mock_addr}/v1");

    // Pre-save discovery with inline api_key.
    let discover_pre = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &auth_hdr,
        Some(&json!({
            "provider_mode": "openai_compatible",
            "base_url": openai_base,
            "api_key": personal_secret
        })),
    )
    .await?;
    assert_eq!(discover_pre.status, 200, "{}", discover_pre.text()?);
    assert!(!discover_pre.text()?.contains(&personal_secret));
    let discover_pre_json = discover_pre.json()?;
    assert_eq!(discover_pre_json["reachable"], true);
    assert_eq!(discover_pre_json["models"][0], "qwen3-capture");
    assert_eq!(discover_pre_json["settings_file_found"], false);

    // Save OpenAiCompatible config with API key and reset overrides back to provider defaults.
    let save_openai = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "openai_compatible",
                "enabled": true,
                "provider_name": "Example Cloud",
                "base_url": openai_base,
                "model": "qwen3-capture",
                "max_tokens": null,
                "temperature_pct": null,
                "api_key": personal_secret
            }
        })),
    )
    .await?;
    assert_eq!(save_openai.status, 200, "{}", save_openai.text()?);
    assert!(!save_openai.text()?.contains(&personal_secret));

    // Verify GET /api/settings and GET /api/personal NEVER leak raw key and show api_key_configured: true.
    let get_settings = http_req(server.addr, "GET", "/api/settings", &auth_hdr, None).await?;
    assert_eq!(get_settings.status, 200);
    let settings_raw = get_settings.text()?;
    assert!(!settings_raw.contains(&personal_secret));
    let settings_json = get_settings.json()?;
    assert_eq!(settings_json["model"]["api_key_configured"], true);
    assert_eq!(
        settings_json["model"]["provider_mode"],
        "open_ai_compatible"
    );
    assert_eq!(settings_json["model"]["follow_provider_defaults"], true);
    assert_eq!(settings_json["effective_model"]["source"], "personal");
    assert_eq!(settings_json["effective_model"]["api_key_configured"], true);

    let get_personal = http_req(server.addr, "GET", "/api/personal", &auth_hdr, None).await?;
    assert_eq!(get_personal.status, 200);
    let personal_raw = get_personal.text()?;
    assert!(!personal_raw.contains(&personal_secret));
    let personal_json = get_personal.json()?;
    assert!(personal_json["desk"]["omlx"].get("api_key").is_none());
    assert_eq!(personal_json["model"]["api_key_configured"], true);
    assert_eq!(personal_json["effective_model"]["source"], "personal");
    assert_eq!(personal_json["is_admin"], true);
    assert_eq!(personal_json["can_override_model"], true);
    assert_eq!(personal_json["demo"], false);

    // Post-save discover without inline api_key reuses stored server-side key.
    let discover_saved = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &auth_hdr,
        Some(&json!({})),
    )
    .await?;
    assert_eq!(discover_saved.status, 200);
    assert!(!discover_saved.text()?.contains(&personal_secret));
    assert_eq!(discover_saved.json()?["reachable"], true);

    // Run assistant & daily briefing against OpenAiCompatible provider.
    let run_c = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "draft_doc",
            "instruction": "Verify OpenAI-compatible bearer auth and smart /v1 joining"
        })),
    )
    .await?;
    assert_eq!(run_c.status, 200, "run_c: {}", run_c.text()?);
    assert_eq!(run_c.json()?["fallback_deterministic"], false);

    let brief_c = http_req(
        server.addr,
        "POST",
        "/api/personal/briefing/generate",
        &auth_hdr,
        Some(&json!({ "mode": "adhoc" })),
    )
    .await?;
    assert_eq!(brief_c.status, 200, "brief_c: {}", brief_c.text()?);
    assert_eq!(brief_c.json()?["generated_by"], "openai:qwen3-capture");

    {
        let guard = recorder.lock().map_err(|_| "lock poisoned")?;
        assert_eq!(
            guard.model_auth_headers.last().and_then(|o| o.as_deref()),
            Some(expected_bearer.as_str())
        );
        assert_eq!(
            guard.chat_auth_headers.last().and_then(|o| o.as_deref()),
            Some(expected_bearer.as_str())
        );
    }

    // Clear API key via clear_api_key: true.
    let clear_key = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "openai_compatible",
                "enabled": true,
                "provider_name": "Example Cloud",
                "base_url": openai_base,
                "model": "qwen3-capture",
                "clear_api_key": true
            }
        })),
    )
    .await?;
    assert_eq!(clear_key.status, 200, "{}", clear_key.text()?);
    let cleared_json = clear_key.json()?;
    assert_eq!(cleared_json["model"]["api_key_configured"], false);
    assert_eq!(cleared_json["effective_model"]["api_key_configured"], false);

    let run_after_clear = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &auth_hdr,
        Some(&json!({
            "kind": "custom",
            "instruction": "Verify cleared key sends no Authorization header"
        })),
    )
    .await?;
    assert_eq!(run_after_clear.status, 200);
    {
        let guard = recorder.lock().map_err(|_| "lock poisoned")?;
        assert!(guard
            .chat_auth_headers
            .last()
            .and_then(|o| o.as_deref())
            .is_none());
    }

    // (e) POST /api/settings/personal updates & persists preferences across restart!
    let save_prefs = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "preferences": {
                "onboarding_completed": true,
                "default_currency": "USD",
                "default_language": "en",
                "landing_view": "tasks",
                "desktop_notifications": true,
                "briefing_hour_local": 8
            }
        })),
    )
    .await?;
    assert_eq!(save_prefs.status, 200, "{}", save_prefs.text()?);
    let prefs_json = save_prefs.json()?;
    assert_eq!(prefs_json["preferences"]["onboarding_completed"], true);
    assert_eq!(prefs_json["preferences"]["default_currency"], "USD");
    assert_eq!(prefs_json["preferences"]["default_language"], "en");
    assert_eq!(prefs_json["preferences"]["landing_view"], "tasks");
    assert_eq!(prefs_json["preferences"]["desktop_notifications"], true);
    assert_eq!(prefs_json["preferences"]["briefing_hour_local"], 8);

    // Restart server and confirm preferences + cleared key persisted cleanly.
    drop(server);
    let restarted = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let persisted = http_req(restarted.addr, "GET", "/api/settings", &auth_hdr, None)
        .await?
        .json()?;
    assert_eq!(persisted["preferences"]["onboarding_completed"], true);
    assert_eq!(persisted["preferences"]["default_currency"], "USD");
    assert_eq!(persisted["preferences"]["default_language"], "en");
    assert_eq!(persisted["preferences"]["landing_view"], "tasks");
    assert_eq!(persisted["model"]["api_key_configured"], false);

    mock_handle.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_settings_org_defaults_company_model_rbac_and_inheritance() -> TestResult {
    let data_dir = TempDir::new("orgdef-data")?;
    let authority_dir = TempDir::new("orgdef-auth")?;

    let company_key = format!("sk-company-secret-{}", Uuid::new_v4());
    let expected_bearer = format!("Bearer {company_key}");
    let recorder = Arc::new(Mutex::new(CaptureProviderRecorder::default()));
    let (company_addr, company_handle) = spawn_capturing_provider(
        Arc::clone(&recorder),
        "company-llm-v1",
        Some(expected_bearer.clone()),
    )
    .await?;

    let server = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let owner_cookie = setup_owner(server.addr).await?;
    let owner_hdr = [("Cookie", owner_cookie.as_str())];

    // Invite & register a regular Member (bob@example.com).
    let invite_resp = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &owner_hdr,
        Some(&json!({ "email": "bob@example.com", "role": "member" })),
    )
    .await?;
    assert_eq!(invite_resp.status, 201, "invite: {}", invite_resp.text()?);
    let invite_code = invite_resp.json()?["invite"]["code"]
        .as_str()
        .ok_or("missing invite code")?
        .to_owned();

    let bob_reg = http_req(
        server.addr,
        "POST",
        "/api/auth/register",
        &[],
        Some(&json!({
            "invite_code": invite_code,
            "display_name": "Bob Member",
            "email": "bob@example.com",
            "password": format!("pw-bob-{}", Uuid::new_v4())
        })),
    )
    .await?;
    assert_eq!(bob_reg.status, 201, "bob register: {}", bob_reg.text()?);
    let bob_cookie = extract_cookie(&bob_reg)?;
    let bob_hdr = [("Cookie", bob_cookie.as_str())];

    let org_defaults_payload = json!({
        "default_language": "en",
        "default_currency": "USD",
        "default_landing_view": "messenger",
        "allow_personal_model_override": false,
        "default_model": {
            "provider_mode": "openai_compatible",
            "enabled": true,
            "provider_name": "Company Gateway",
            "base_url": format!("http://{company_addr}/v1"),
            "model": "company-llm-v1",
            "api_key": company_key
        }
    });

    // (d1) Regular member MUST get 403 Forbidden on POST /api/settings/org-defaults and org_defaults probe!
    let member_org_update = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &bob_hdr,
        Some(&org_defaults_payload),
    )
    .await?;
    assert_eq!(member_org_update.status, 403);

    let member_org_probe = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &bob_hdr,
        Some(&json!({ "scope": "org_defaults" })),
    )
    .await?;
    assert_eq!(member_org_probe.status, 403);

    // (d2) Admin/Owner sets OrgDefaultsConfig via POST /api/settings/org-defaults.
    let admin_org_update = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &owner_hdr,
        Some(&org_defaults_payload),
    )
    .await?;
    assert_eq!(
        admin_org_update.status,
        200,
        "admin org defaults: {}",
        admin_org_update.text()?
    );
    assert!(!admin_org_update.text()?.contains(&company_key));
    let org_updated_json = admin_org_update.json()?;
    assert_eq!(
        org_updated_json["org_defaults"]["allow_personal_model_override"],
        false
    );
    assert_eq!(
        org_updated_json["org_defaults"]["default_model"]["api_key_configured"],
        true
    );

    // Admin can probe org_defaults using the saved server-side company key.
    let admin_org_probe = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &owner_hdr,
        Some(&json!({ "scope": "org_defaults" })),
    )
    .await?;
    assert_eq!(admin_org_probe.status, 200, "{}", admin_org_probe.text()?);
    assert!(!admin_org_probe.text()?.contains(&company_key));
    assert_eq!(admin_org_probe.json()?["reachable"], true);
    assert_eq!(admin_org_probe.json()?["selected_model"], "company-llm-v1");

    // (d3) Member inspects GET /api/settings and GET /api/personal:
    //      - sees effective_model.source == "company_default"
    //      - can_override_model == false, is_admin == false
    //      - NEVER receives company API key!
    let bob_settings = http_req(server.addr, "GET", "/api/settings", &bob_hdr, None).await?;
    assert_eq!(bob_settings.status, 200);
    assert!(!bob_settings.text()?.contains(&company_key));
    let bob_settings_json = bob_settings.json()?;
    assert_eq!(bob_settings_json["is_admin"], false);
    assert_eq!(bob_settings_json["can_override_model"], false);
    assert_eq!(
        bob_settings_json["effective_model"]["source"],
        "company_default"
    );
    assert_eq!(
        bob_settings_json["effective_model"]["model"],
        "company-llm-v1"
    );
    assert_eq!(
        bob_settings_json["effective_model"]["api_key_configured"],
        true
    );
    assert!(bob_settings_json["authority_anchor"]["path"].is_null());

    let bob_personal = http_req(server.addr, "GET", "/api/personal", &bob_hdr, None).await?;
    assert_eq!(bob_personal.status, 200);
    assert!(!bob_personal.text()?.contains(&company_key));
    let bob_personal_json = bob_personal.json()?;
    assert_eq!(bob_personal_json["is_admin"], false);
    assert_eq!(bob_personal_json["can_override_model"], false);
    assert_eq!(
        bob_personal_json["effective_model"]["source"],
        "company_default"
    );

    // (d4) Member gets 403 Forbidden trying to override personal model (both /api/settings/personal and /api/personal/omlx/config).
    let bob_override_settings = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &bob_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": "http://127.0.0.1:8000"
            }
        })),
    )
    .await?;
    assert_eq!(bob_override_settings.status, 403);

    let bob_override_legacy = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/config",
        &bob_hdr,
        Some(&json!({
            "provider_mode": "openai_compatible",
            "enabled": true,
            "base_url": format!("http://{company_addr}/v1")
        })),
    )
    .await?;
    assert_eq!(bob_override_legacy.status, 403);

    // Member CAN still update personal UI preferences when model override is locked.
    let bob_prefs_ok = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &bob_hdr,
        Some(&json!({
            "preferences": {
                "onboarding_completed": true,
                "default_currency": "EUR",
                "default_language": "en",
                "landing_view": "messenger"
            }
        })),
    )
    .await?;
    assert_eq!(bob_prefs_ok.status, 200, "{}", bob_prefs_ok.text()?);
    assert_eq!(
        bob_prefs_ok.json()?["preferences"]["default_currency"],
        "EUR"
    );

    // (d5) Member probes company_default (without seeing key; spoofed base_url is ignored!)
    //      and runs assistant + daily briefing via CompanyDefault.
    let bob_company_probe = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &bob_hdr,
        Some(&json!({
            "scope": "company_default",
            "base_url": "https://attacker.example.com/v1"
        })),
    )
    .await?;
    assert_eq!(
        bob_company_probe.status,
        200,
        "{}",
        bob_company_probe.text()?
    );
    assert!(!bob_company_probe.text()?.contains(&company_key));
    assert_eq!(bob_company_probe.json()?["reachable"], true);
    assert_eq!(
        bob_company_probe.json()?["selected_model"],
        "company-llm-v1"
    );

    let bob_run = http_req(
        server.addr,
        "POST",
        "/api/personal/assistant/run",
        &bob_hdr,
        Some(&json!({
            "kind": "research_memo",
            "instruction": "Run via inherited company default model"
        })),
    )
    .await?;
    assert_eq!(bob_run.status, 200, "bob run: {}", bob_run.text()?);
    assert!(!bob_run.text()?.contains(&company_key));
    let bob_run_json = bob_run.json()?;
    assert_eq!(bob_run_json["fallback_deterministic"], false);
    assert_eq!(bob_run_json["model"], "company-llm-v1");

    let bob_brief = http_req(
        server.addr,
        "POST",
        "/api/personal/briefing/generate",
        &bob_hdr,
        Some(&json!({ "mode": "morning" })),
    )
    .await?;
    assert_eq!(bob_brief.status, 200, "bob brief: {}", bob_brief.text()?);
    assert_eq!(bob_brief.json()?["generated_by"], "company:company-llm-v1");

    {
        let guard = recorder.lock().map_err(|_| "lock poisoned")?;
        assert_eq!(
            guard.chat_auth_headers.last().and_then(|o| o.as_deref()),
            Some(expected_bearer.as_str())
        );
        let captured = guard
            .chat_bodies
            .last()
            .ok_or("missing company chat body")?;
        assert!(captured.get("max_tokens").is_none());
        assert!(captured.get("temperature").is_none());
    }

    // Verify Cordon audit chain stayed valid and never logged raw company_key.
    let audit_resp = http_req(
        server.addr,
        "GET",
        "/api/admin/audit/verify",
        &owner_hdr,
        None,
    )
    .await?;
    assert_eq!(audit_resp.status, 200);
    assert_eq!(audit_resp.json()?["cordon_audit"]["valid"], true);

    let audit_list = http_req(server.addr, "GET", "/api/audit", &owner_hdr, None).await?;
    assert_eq!(audit_list.status, 200);
    assert!(!audit_list.text()?.contains(&company_key));

    // Verify org_defaults persists across server restart.
    drop(server);
    let restarted = spawn_server(
        Some(data_dir.path().to_owned()),
        Some(authority_dir.path().to_owned()),
    )
    .await?;
    let bob_after_restart = http_req(restarted.addr, "GET", "/api/settings", &bob_hdr, None)
        .await?
        .json()?;
    assert_eq!(
        bob_after_restart["effective_model"]["source"],
        "company_default"
    );
    assert_eq!(bob_after_restart["can_override_model"], false);
    assert_eq!(
        bob_after_restart["org_defaults"]["default_model"]["api_key_configured"],
        true
    );

    company_handle.abort();
    Ok(())
}
