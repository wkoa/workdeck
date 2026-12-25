//! End-to-End tests for:
//! 1. Multi-turn streaming Agent Thread SSE runtime (`POST /api/personal/agent/threads/{id}/turns`)
//!    with live multi-chunk token deltas, iterative L0ReadOnly tools, and `follow_provider_defaults`
//!    (`max_tokens` / `temperature` omitted).
//! 2. L1/L2 `propose_action` consent staging (native `tool_calls` + fenced JSON fallback) and
//!    owner approve/reject execution via `/actions/{action_id}/decision`.
//! 3. Detached `--authority-dir` goal withdrawal and snapshot rollback fail-closed blocking.
//! 4. Tamper-evident `GET /receipt` export & read-only `POST /replay` verification with Charter
//!    honesty notices and zero secret leakage.
//! 5. Cross-vendor security regressions: backup secret redaction, origin-change key clearing,
//!    empty `{}` partial org-defaults preservation, atomic combined personal settings, locked
//!    non-admin `403` on custom URL discovery, and unified `is_admin` across `/api/personal`
//!    and `/api/settings` for Owner/Admin/Member.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::HeaderMap;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;
use workdeck_server::app::{bind_and_prepare, ServerConfig};
use workdeck_server::outbound::send_http_request_stream;
use workdeck_storage::VerifiedBackupBundle;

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
        let path =
            std::env::temp_dir().join(format!("workdeck-agent-thread-{label}-{}", Uuid::new_v4()));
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

#[derive(Debug, Clone)]
struct SseEventRecord {
    event: String,
    data: Value,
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
        .ok_or("malformed HTTP response")?;
    let head = std::str::from_utf8(&raw[..sep])?;
    let body = raw[sep + 4..].to_vec();

    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("missing HTTP status line")?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .ok_or("missing status code")?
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

async fn post_sse_turn(
    addr: SocketAddr,
    cookie: &str,
    thread_id: &str,
    body: &Value,
) -> TestResult<(u16, HashMap<String, String>, String, Vec<SseEventRecord>)> {
    let url = format!("http://{addr}/api/personal/agent/threads/{thread_id}/turns");
    let bytes = serde_json::to_vec(body)?;
    let mut resp = send_http_request_stream(
        "POST",
        &url,
        &[
            ("Content-Type", "application/json"),
            ("Accept", "text/event-stream"),
            ("Cookie", cookie),
        ],
        Some(bytes),
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| format!("SSE request failed: {e}"))?;

    let mut raw_bytes = Vec::new();
    while let Some(chunk) = resp.chunks.recv().await {
        let data = chunk.map_err(|e| format!("SSE chunk error: {e}"))?;
        raw_bytes.extend_from_slice(&data);
    }
    let raw_text = String::from_utf8(raw_bytes)?;

    let mut events = Vec::new();
    let mut current_event = String::new();
    let mut data_lines: Vec<String> = Vec::new();

    for line in raw_text.lines() {
        if line.is_empty() {
            if !data_lines.is_empty() {
                let joined = data_lines.join("\n");
                let parsed: Value = serde_json::from_str(&joined).unwrap_or(Value::String(joined));
                events.push(SseEventRecord {
                    event: if current_event.is_empty() {
                        "message".to_owned()
                    } else {
                        current_event.clone()
                    },
                    data: parsed,
                });
            }
            current_event.clear();
            data_lines.clear();
            continue;
        }
        if let Some(ev) = line.strip_prefix("event:") {
            current_event = ev.trim().to_owned();
        } else if let Some(d) = line.strip_prefix("data:") {
            data_lines.push(d.trim().to_owned());
        }
    }
    if !data_lines.is_empty() {
        let joined = data_lines.join("\n");
        let parsed: Value = serde_json::from_str(&joined).unwrap_or(Value::String(joined));
        events.push(SseEventRecord {
            event: if current_event.is_empty() {
                "message".to_owned()
            } else {
                current_event
            },
            data: parsed,
        });
    }

    let headers: HashMap<String, String> = resp.headers.into_iter().collect();
    Ok((resp.status, headers, raw_text, events))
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
            "organization_name": "Example Agent Studio",
            "display_name": "Alice Owner",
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
    assert_eq!(resp.status, 200, "personal cmd failed: {}", resp.text()?);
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
    assert_eq!(resp.status, 202, "expected 202 L2: {}", resp.text()?);
    let req_id = resp.json()?["consent"]["requestId"]
        .as_str()
        .ok_or("missing consent requestId")?
        .to_owned();
    let confirm = http_req(
        addr,
        "POST",
        "/api/personal/confirm",
        &[("Cookie", cookie)],
        Some(&json!({
            "requestId": req_id,
            "approved": true,
        })),
    )
    .await?;
    assert_eq!(confirm.status, 200, "confirm failed: {}", confirm.text()?);
    Ok(confirm.json()?["target"].clone())
}

#[derive(Default)]
struct StreamMockRecorder {
    requests: Vec<Value>,
    auth_headers: Vec<Option<String>>,
}

async fn spawn_streaming_agent_mock(
    recorder: Arc<Mutex<StreamMockRecorder>>,
) -> TestResult<(SocketAddr, JoinHandle<()>)> {
    let rec_chat = Arc::clone(&recorder);
    let rec_models = Arc::clone(&recorder);

    let app = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let rec = Arc::clone(&rec_models);
                async move {
                    if let Ok(mut g) = rec.lock() {
                        g.auth_headers.push(
                            headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(ToOwned::to_owned),
                        );
                    }
                    Json(json!({
                        "object": "list",
                        "data": [
                            { "id": "qwen3-35b-a3b-local", "object": "model" }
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
                    if let Ok(mut g) = rec.lock() {
                        g.requests.push(body.clone());
                        g.auth_headers.push(
                            headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(ToOwned::to_owned),
                        );
                    }

                    let messages = body["messages"].as_array().cloned().unwrap_or_default();
                    let has_tool_msg = messages.iter().any(|m| m["role"] == "tool");
                    let last_user = messages
                        .iter()
                        .rev()
                        .find(|m| m["role"] == "user")
                        .and_then(|m| m["content"].as_str())
                        .unwrap_or("")
                        .to_owned();

                    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(32);
                    tokio::spawn(async move {
                        if last_user.contains("PROPOSE_REMINDER") {
                            let due_at = (Utc::now() + chrono::Duration::hours(4)).to_rfc3339();
                            let args = json!({
                                "summary": "Remind Alice to send Q1 invoice",
                                "action": {
                                    "kind": "create_reminder",
                                    "title": "Send Q1 invoice to Example Studio",
                                    "due_at": due_at,
                                    "recurrence": "once"
                                }
                            })
                            .to_string();
                            let split = args.len() / 2;
                            let part1 = &args[..split];
                            let part2 = &args[split..];

                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [{
                                                    "index": 0,
                                                    "id": "call_rem_1",
                                                    "type": "function",
                                                    "function": {
                                                        "name": "propose_action",
                                                        "arguments": part1
                                                    }
                                                }]
                                            }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [{
                                                    "index": 0,
                                                    "function": {
                                                        "arguments": part2
                                                    }
                                                }]
                                            }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                            return;
                        }

                        if last_user.contains("FENCED_TASK") {
                            let fenced = "```json\n{\"tool_call\":{\"name\":\"propose_action\",\"arguments\":{\"summary\":\"Create Kanban task for hardware bench\",\"action\":{\"kind\":\"create_kanban_task\",\"title\":\"Verify hardware bench firmware\",\"description\":\"Run thermal burn-in checks\",\"priority\":\"high\",\"due_date\":null}}}}\n```";
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": { "content": fenced }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                            return;
                        }

                        if last_user.contains("SLOW_STREAM") {
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": { "content": "Streaming in progress... " }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            tokio::time::sleep(Duration::from_millis(450)).await;
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": { "content": "completed cleanly." }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                            return;
                        }

                        if !has_tool_msg && last_user.contains("CHECK_NINE_TOOLS") {
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [
                                                    {
                                                        "index": 0,
                                                        "id": "call_opc_fmt_1",
                                                        "type": "function",
                                                        "function": {
                                                            "name": "personal__opc_overview",
                                                            "arguments": "{}"
                                                        }
                                                    },
                                                    {
                                                        "index": 1,
                                                        "id": "call_cal_2",
                                                        "type": "function",
                                                        "function": {
                                                            "name": "workspace__list_calendar",
                                                            "arguments": "{\"days_ahead\":7}"
                                                        }
                                                    },
                                                    {
                                                        "index": 2,
                                                        "id": "call_app_3",
                                                        "type": "function",
                                                        "function": {
                                                            "name": "workspace__list_approvals",
                                                            "arguments": "{\"status\":\"pending\"}"
                                                        }
                                                    },
                                                    {
                                                        "index": 3,
                                                        "id": "call_pilot_4",
                                                        "type": "function",
                                                        "function": {
                                                            "name": "personal__pilot_status",
                                                            "arguments": "{}"
                                                        }
                                                    }
                                                ]
                                            }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                            return;
                        }

                        if !has_tool_msg && last_user.contains("CHECK_OPC_AND_NOTES") {
                            // Stream TWO parallel L0ReadOnly tool calls incrementally.
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [
                                                    {
                                                        "index": 0,
                                                        "id": "call_opc_1",
                                                        "type": "function",
                                                        "function": {
                                                            "name": "personal__opc_overview",
                                                            "arguments": "{}"
                                                        }
                                                    },
                                                    {
                                                        "index": 1,
                                                        "id": "call_notes_2",
                                                        "type": "function",
                                                        "function": {
                                                            "name": "personal__search_notes",
                                                            "arguments": "{\"query\":\"kickoff\"}"
                                                        }
                                                    }
                                                ]
                                            }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                            return;
                        }

                        // Synthesized streaming multi-chunk reply.
                        let chunks = if has_tool_msg {
                            vec![
                                "Verified live OPC pipeline: ",
                                "Example Studio deal is active, ",
                                "and the kickoff note was located.",
                            ]
                        } else {
                            vec!["Follow-up acknowledged ", "with thread history intact."]
                        };

                        for chunk in chunks {
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": { "content": chunk }
                                        }]
                                    })
                                    .to_string(),
                                )))
                                .await;
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        let _ = tx
                            .send(Ok(Event::default().data(
                                json!({
                                    "model": "qwen3-35b-a3b-local",
                                    "choices": [],
                                    "usage": {
                                        "prompt_tokens": 140,
                                        "completion_tokens": 28
                                    }
                                })
                                .to_string(),
                            )))
                            .await;
                        let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                    });

                    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
                        rx.recv().await.map(|item| (item, rx))
                    });
                    Sse::new(stream)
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
async fn streaming_agent_thread_executes_iterative_l0_tools_and_omits_default_params() -> TestResult
{
    let data_dir = TempDir::new("stream-l0")?;
    let server = spawn_server(Some(data_dir.path().to_path_buf()), None).await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    // Static asset & OpenAPI discovery sanity checks.
    let js_resp = http_req(server.addr, "GET", "/agent_thread.js", &[], None).await?;
    assert_eq!(js_resp.status, 200);
    assert!(js_resp
        .headers
        .get("content-type")
        .is_some_and(|ct| ct.contains("javascript")));

    let openapi_resp = http_req(server.addr, "GET", "/api/openapi.json", &[], None).await?;
    assert_eq!(openapi_resp.status, 200);
    let openapi = openapi_resp.json()?;
    assert!(openapi["paths"]["/api/personal/agent/threads"].is_object());
    assert!(openapi["paths"]["/api/personal/agent/threads/{id}"]["get"].is_object());
    assert!(openapi["paths"]["/api/personal/agent/threads/{id}"]["patch"].is_object());
    assert!(openapi["paths"]["/api/personal/agent/threads/{id}"]["delete"].is_object());
    assert!(openapi["paths"]["/api/personal/agent/threads/{id}/turns"].is_object());
    assert!(openapi["paths"]["/api/personal/agent/threads/{id}/receipt"].is_object());
    assert!(openapi["paths"]["/api/personal/agent/threads/{id}/replay"].is_object());
    assert!(openapi["paths"]["/api/personal/pilot/evidence-pack"]["get"].is_object());

    // Start streaming mock oMLX server & configure owner model with follow_provider_defaults = true.
    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;
    let secret_key = format!("sk-stream-test-{}", Uuid::new_v4().simple());

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local",
                "api_key": secret_key
            }
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200, "{}", cfg_resp.text()?);

    // Seed an OPC deal and a private inbox note.
    let deal_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/opc/deals",
        &auth_hdr,
        Some(&json!({
            "client_name": "Example Studio",
            "project_title": "Edge Gateway Audit",
            "stage": "active",
            "quoted_minor": 400000,
            "paid_minor": 100000,
            "currency": "CNY",
            "notes": "Milestone 1 underway"
        })),
    )
    .await?;
    assert_eq!(deal_resp.status, 201);

    let _opc = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;
    let _note = personal_cmd_ok(
        server.addr,
        &cookie,
        2,
        json!({
            "kind": "inbox",
            "input": {
                "type": "capture",
                "text": "Example Studio kickoff checklist verified today.",
                "opc": true
            }
        }),
    )
    .await?;

    // List threads -> confirms all 9 L0 tools advertised.
    let list_resp = http_req(
        server.addr,
        "GET",
        "/api/personal/agent/threads",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(list_resp.status, 200);
    let tools = list_resp.json()?["tools"]
        .as_array()
        .ok_or("missing tools")?
        .clone();
    assert_eq!(tools.len(), 9);
    for expected_tool in [
        "personal.search_notes",
        "personal.list_tasks",
        "personal.opc_overview",
        "personal.list_reminders",
        "workspace.search_mail",
        "workspace.search_docs",
        "workspace.list_calendar",
        "workspace.list_approvals",
        "personal.pilot_status",
    ] {
        assert!(
            tools.iter().any(|t| t["name"] == expected_tool),
            "missing advertised L0 tool {expected_tool}"
        );
    }

    // Create thread.
    let create_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({
            "title": "OPC Pipeline & Notes Review",
            "max_turns": 6,
            "max_tool_calls": 10
        })),
    )
    .await?;
    assert_eq!(create_resp.status, 201, "{}", create_resp.text()?);
    let thread_id = create_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing thread id")?
        .to_owned();

    // Execute streaming turn triggering 2 L0ReadOnly tool calls + synthesized multi-chunk reply.
    let (status, headers, raw_sse, events) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "CHECK_OPC_AND_NOTES please summarize" }),
    )
    .await?;
    assert_eq!(status, 200, "raw sse: {raw_sse}");
    assert!(headers
        .get("content-type")
        .is_some_and(|ct| ct.contains("text/event-stream")));
    assert_eq!(
        headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    assert!(!raw_sse.contains(&secret_key), "API key leaked in SSE!");

    let names: Vec<&str> = events.iter().map(|e| e.event.as_str()).collect();
    assert_eq!(names.first(), Some(&"turn_start"));
    assert_eq!(names.last(), Some(&"turn_end"));

    let tool_calls: Vec<&SseEventRecord> =
        events.iter().filter(|e| e.event == "tool_call").collect();
    let tool_results: Vec<&SseEventRecord> =
        events.iter().filter(|e| e.event == "tool_result").collect();
    let deltas: Vec<&SseEventRecord> = events.iter().filter(|e| e.event == "delta").collect();
    assert_eq!(tool_calls.len(), 2);
    assert_eq!(tool_results.len(), 2);
    assert!(
        deltas.len() >= 3,
        "expected multi-chunk delta streaming, got {deltas:?}"
    );
    assert_eq!(tool_calls[0].data["tool_name"], "personal.opc_overview");
    assert_eq!(tool_calls[1].data["tool_name"], "personal.search_notes");
    assert_eq!(tool_results[0].data["item_count"], 1);
    assert_eq!(tool_results[1].data["item_count"], 1);

    let turn_end = &events
        .iter()
        .find(|e| e.event == "turn_end")
        .ok_or("missing turn_end")?
        .data;
    assert_eq!(turn_end["chain_valid"], true);
    assert_eq!(turn_end["tool_calls_used"], 2);
    assert_eq!(turn_end["fallback_deterministic"], false);
    assert_eq!(turn_end["cost_status"], "unknown_local_power_hardware");
    assert!(turn_end["reply_text"]
        .as_str()
        .is_some_and(|s| s.contains("Example Studio deal is active")));

    // Inspect recorded upstream requests: MUST have stream=true, OMIT max_tokens & temperature,
    // and pass real tool outputs in step #2!
    {
        let rec = recorder.lock().map_err(|_| "lock poisoned")?;
        assert_eq!(rec.requests.len(), 2);
        for req in &rec.requests {
            assert_eq!(req["stream"], true);
            assert!(
                req.get("max_tokens").is_none(),
                "max_tokens MUST be omitted when following provider defaults: {req}"
            );
            assert!(
                req.get("temperature").is_none(),
                "temperature MUST be omitted when following provider defaults: {req}"
            );
        }
        let step2_str = rec.requests[1].to_string();
        assert!(step2_str.contains("Example Studio"));
        assert!(step2_str.contains("kickoff checklist verified"));
        assert_eq!(
            rec.auth_headers.first().and_then(|h| h.as_deref()),
            Some(format!("Bearer {secret_key}").as_str())
        );
    }

    // Turn 2: confirm multi-turn history persists and thread chain stays intact.
    let (status2, _, _, events2) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "Thanks, follow up on that." }),
    )
    .await?;
    assert_eq!(status2, 200);
    let end2 = &events2
        .iter()
        .find(|e| e.event == "turn_end")
        .ok_or("missing turn_end 2")?
        .data;
    assert_eq!(end2["turn_index"], 2);
    assert_eq!(end2["chain_valid"], true);

    // Offline deterministic fallback when model is disabled: still runs L0 tools honestly.
    let disable_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({ "model": { "enabled": false } })),
    )
    .await?;
    assert_eq!(disable_resp.status, 200);
    let (status3, _, raw_sse3, events3) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "Check my OPC overview offline" }),
    )
    .await?;
    assert_eq!(status3, 200);
    assert!(!raw_sse3.contains(&secret_key));
    assert!(events3
        .iter()
        .any(|e| e.event == "tool_result" && e.data["tool_name"] == "personal.opc_overview"));
    let end3 = &events3
        .iter()
        .find(|e| e.event == "turn_end")
        .ok_or("missing turn_end 3")?
        .data;
    assert_eq!(end3["fallback_deterministic"], true);
    assert_eq!(end3["chain_valid"], true);

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn l1_l2_propose_action_stages_consent_and_executes_only_after_owner_approval() -> TestResult
{
    let server = spawn_server(None, None).await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local"
            }
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200);

    let create_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({ "title": "Consent Flow Thread" })),
    )
    .await?;
    assert_eq!(create_resp.status, 201);
    let thread_id = create_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing thread id")?
        .to_owned();

    // 1. Native tool_call `propose_action` (`create_reminder`) -> emits `consent_required`, does NOT create reminder yet!
    let (st, _, _, events) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "Please PROPOSE_REMINDER for Q1 invoice" }),
    )
    .await?;
    assert_eq!(st, 200);
    let consent_ev = events
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing consent_required SSE event")?;
    let action_id = consent_ev.data["action_id"]
        .as_str()
        .ok_or("missing action_id")?
        .to_owned();
    assert_eq!(consent_ev.data["risk_tier"], "L1");

    // Verify reminder does NOT exist yet before approval.
    let brief_before = http_req(
        server.addr,
        "GET",
        "/api/personal/briefing",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(brief_before.status, 200);
    assert!(!brief_before.text()?.contains("Send Q1 invoice"));

    // Thread detail reports awaiting_consent + pending action.
    let detail_before = http_req(
        server.addr,
        "GET",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(detail_before.status, 200);
    let db_json = detail_before.json()?;
    assert_eq!(db_json["thread"]["status"], "awaiting_consent");
    assert_eq!(db_json["chain_valid"], true);
    assert_eq!(db_json["pending_actions"].as_array().map(Vec::len), Some(1));

    // Approve the action -> creates real reminder & transitions thread back to active!
    let approve_resp = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{thread_id}/actions/{action_id}/decision"),
        &auth_hdr,
        Some(&json!({ "decision": "approve", "note": "Approved by owner" })),
    )
    .await?;
    assert_eq!(approve_resp.status, 200, "{}", approve_resp.text()?);
    let app_json = approve_resp.json()?;
    assert_eq!(app_json["action"]["status"], "approved");
    assert!(app_json["action"]["receipt_ref"]
        .as_str()
        .is_some_and(|r| r.starts_with("reminder:")));
    assert_eq!(app_json["thread"]["status"], "active");

    let brief_after = http_req(
        server.addr,
        "GET",
        "/api/personal/briefing",
        &auth_hdr,
        None,
    )
    .await?;
    assert!(brief_after
        .text()?
        .contains("Send Q1 invoice to Example Studio"));

    // 2. Fallback fenced JSON `propose_action` (`create_kanban_task`) -> reject -> verify task NOT created!
    let (st2, _, _, events2) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "Please FENCED_TASK for hardware bench" }),
    )
    .await?;
    assert_eq!(st2, 200);
    let consent_ev2 = events2
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing fenced consent_required event")?;
    let action_id2 = consent_ev2.data["action_id"]
        .as_str()
        .ok_or("missing action_id2")?
        .to_owned();

    let reject_resp = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{thread_id}/actions/{action_id2}/decision"),
        &auth_hdr,
        Some(&json!({ "decision": "reject", "note": "Not needed yet" })),
    )
    .await?;
    assert_eq!(reject_resp.status, 200, "{}", reject_resp.text()?);
    assert_eq!(reject_resp.json()?["action"]["status"], "rejected");
    assert_eq!(reject_resp.json()?["thread"]["status"], "active");

    let tasks_resp = http_req(server.addr, "GET", "/api/tasks", &auth_hdr, None).await?;
    assert!(!tasks_resp
        .text()?
        .contains("Verify hardware bench firmware"));

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn detached_authority_goal_withdrawal_and_rollback_block_approval_fail_closed() -> TestResult
{
    let data_dir = TempDir::new("auth-rollback-data")?;
    let authority_dir = TempDir::new("auth-rollback-anchor")?;
    let server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local"
            }
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200);

    // Open OPC project and build + approve full G0 -> G5 goal chain anchored in detached `--authority-dir`.
    let _ = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;
    let mut rev: u64 = 2;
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
                    "purpose": format!("Anchored {level} operating goal"),
                    "criteria": [format!("Verify {level} receipt")],
                    "effects": ["internal_read"],
                    "max_starts": max_starts,
                    "planned_minutes": planned_minutes
                }
            }),
        )
        .await?;
        rev += 1;
        let gid_str = gid.as_str().ok_or("goal uuid")?.to_owned();
        let _ = personal_cmd_l2_approve(
            server.addr,
            &cookie,
            rev,
            json!({
                "kind": "goal",
                "input": {
                    "type": "approve",
                    "id": gid_str,
                    "version": 1
                }
            }),
        )
        .await?;
        rev += 1;
        parent = json!({ "id": gid_str, "version": 1 });
        if level == "g4" {
            g4_id = gid_str.clone();
        }
        if level == "g5" {
            g5_id = gid_str;
        }
    }

    // Create thread bound to G5 v1, stage a Kanban task proposal, then WITHDRAW G5 v1.
    let t1_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({
            "title": "Goal Withdrawal Test",
            "goal_key": { "id": g5_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(t1_resp.status, 201, "{}", t1_resp.text()?);
    let t1_id = t1_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing t1 id")?
        .to_owned();

    let (st1, _, _, evs1) = post_sse_turn(
        server.addr,
        &cookie,
        &t1_id,
        &json!({ "message": "FENCED_TASK under G5" }),
    )
    .await?;
    assert_eq!(st1, 200);
    assert!(evs1
        .iter()
        .any(|e| e.event == "goal_check" && e.data["passed"] == true));
    let action1_id = evs1
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing consent_required")?
        .data["action_id"]
        .as_str()
        .ok_or("missing action1_id")?
        .to_owned();

    // Withdraw G5 v1 via L2 confirm.
    let _ = personal_cmd_l2_approve(
        server.addr,
        &cookie,
        rev,
        json!({
            "kind": "goal",
            "input": {
                "type": "withdraw",
                "id": g5_id,
                "version": 1
            }
        }),
    )
    .await?;
    rev += 1;

    // Creating a new thread with withdrawn G5 v1 MUST fail with 409 Conflict!
    let bad_create = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({
            "title": "Should Fail",
            "goal_key": { "id": g5_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(bad_create.status, 409);

    // Approving action1 after G5 withdrawal MUST fail closed with 409 Conflict!
    let blocked_withdraw = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{t1_id}/actions/{action1_id}/decision"),
        &auth_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(
        blocked_withdraw.status,
        409,
        "expected 409 on withdrawn goal: {}",
        blocked_withdraw.text()?
    );
    let tasks_check = http_req(server.addr, "GET", "/api/tasks", &auth_hdr, None).await?;
    assert!(!tasks_check
        .text()?
        .contains("Verify hardware bench firmware"));

    // Part 2: Snapshot Rollback Attack against detached `--authority-dir`!
    // Create & approve a fresh G5 goal under G4 v1, stage a reminder proposal,
    // snapshot data_dir, advance detached authority anchor via note capture, then restore
    // old data_dir snapshot and restart server -> approval MUST fail closed with 409!
    let g5_fresh = personal_cmd_ok(
        server.addr,
        &cookie,
        rev,
        json!({
            "kind": "goal",
            "input": {
                "type": "propose",
                "level": "g5",
                "parent": { "id": g4_id, "version": 1 },
                "revises": Value::Null,
                "purpose": "Fresh G5 rollback-defense goal",
                "criteria": ["Verify rollback protection"],
                "effects": ["internal_read"],
                "max_starts": 2,
                "planned_minutes": 30
            }
        }),
    )
    .await?;
    rev += 1;
    let g5_fresh_id = g5_fresh.as_str().ok_or("g5 fresh")?.to_owned();
    let _ = personal_cmd_l2_approve(
        server.addr,
        &cookie,
        rev,
        json!({
            "kind": "goal",
            "input": {
                "type": "approve",
                "id": g5_fresh_id,
                "version": 1
            }
        }),
    )
    .await?;
    rev += 1;

    let t2_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({
            "title": "Rollback Defense Thread",
            "goal_key": { "id": g5_fresh_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(t2_resp.status, 201, "{}", t2_resp.text()?);
    let t2_id = t2_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing t2 id")?
        .to_owned();

    let (st2, _, _, evs2) = post_sse_turn(
        server.addr,
        &cookie,
        &t2_id,
        &json!({ "message": "PROPOSE_REMINDER under fresh G5" }),
    )
    .await?;
    assert_eq!(st2, 200);
    let action2_id = evs2
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing action2 consent_required")?
        .data["action_id"]
        .as_str()
        .ok_or("missing action2_id")?
        .to_owned();

    // Backup data_dir snapshot bytes BEFORE advancing detached authority anchor.
    let snapshot_path = data_dir.path().join("state.json");
    let pre_advance_snapshot = std::fs::read(&snapshot_path)?;

    // Advance detached authority anchor by capturing an anchored note.
    let _ = personal_cmd_ok(
        server.addr,
        &cookie,
        rev,
        json!({
            "kind": "inbox",
            "input": {
                "type": "capture",
                "text": "Advance detached authority sequence ahead of stale snapshot.",
                "opc": false
            }
        }),
    )
    .await?;

    // Simulate rollback attack: shut down server, overwrite data_dir snapshot with older copy, restart!
    drop(server);
    std::fs::write(&snapshot_path, pre_advance_snapshot)?;
    let rolled_back_server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;

    let blocked_rollback = http_req(
        rolled_back_server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{t2_id}/actions/{action2_id}/decision"),
        &auth_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(
        blocked_rollback.status,
        409,
        "expected 409 rollback_detected: {}",
        blocked_rollback.text()?
    );
    let brief_after_rb = http_req(
        rolled_back_server.addr,
        "GET",
        "/api/personal/briefing",
        &auth_hdr,
        None,
    )
    .await?;
    assert!(!brief_after_rb.text()?.contains("Send Q1 invoice"));

    // Neither PilotEvidencePack nor ThreadReceiptBundle may expose a head hash when rollback is detected.
    let rb_pack = http_req(
        rolled_back_server.addr,
        "GET",
        "/api/personal/pilot/evidence-pack",
        &auth_hdr,
        None,
    )
    .await?
    .json()?;
    assert_eq!(rb_pack["authority_anchor"]["active"], false);
    assert!(rb_pack["authority_anchor"]["head"].is_null());
    assert_eq!(rb_pack["authority_anchor"]["entries"], 0);

    let rb_receipt = http_req(
        rolled_back_server.addr,
        "GET",
        &format!("/api/personal/agent/threads/{t2_id}/receipt"),
        &auth_hdr,
        None,
    )
    .await?
    .json()?;
    assert_eq!(rb_receipt["authority_anchor_active"], false);
    assert!(rb_receipt["authority_anchor_head"].is_null());

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn receipt_export_and_deterministic_replay_verify_chain_and_charter_honesty() -> TestResult {
    let data_dir = TempDir::new("receipt-data")?;
    let authority_dir = TempDir::new("receipt-anchor")?;
    let server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;
    let secret_key = format!("sk-receipt-secret-{}", Uuid::new_v4().simple());

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local",
                "api_key": secret_key
            }
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200);

    // Anchor an event so detached authority head is populated.
    let _ = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;

    let create_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({ "title": "Receipt & Replay Audit Thread" })),
    )
    .await?;
    assert_eq!(create_resp.status, 201);
    let thread_id = create_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing thread id")?
        .to_owned();

    // Turn 1: L0 tool calls.
    let (st1, _, _, _) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "CHECK_OPC_AND_NOTES" }),
    )
    .await?;
    assert_eq!(st1, 200);

    // Turn 2: L1 proposed reminder + approve.
    let (st2, _, _, evs2) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "PROPOSE_REMINDER" }),
    )
    .await?;
    assert_eq!(st2, 200);
    let action_id = evs2
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing consent_required")?
        .data["action_id"]
        .as_str()
        .ok_or("missing action_id")?
        .to_owned();
    let app_resp = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{thread_id}/actions/{action_id}/decision"),
        &auth_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(app_resp.status, 200);

    // GET /receipt
    let receipt_resp = http_req(
        server.addr,
        "GET",
        &format!("/api/personal/agent/threads/{thread_id}/receipt"),
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(receipt_resp.status, 200, "{}", receipt_resp.text()?);
    let receipt_text = receipt_resp.text()?;
    assert!(
        !receipt_text.contains(&secret_key),
        "secret leaked in receipt"
    );
    let receipt = receipt_resp.json()?;
    assert_eq!(receipt["chain_valid"], true);
    assert_eq!(receipt["authority_anchor_active"], true);
    assert!(receipt["authority_anchor_head"]
        .as_str()
        .is_some_and(|h| !h.is_empty()));
    assert_eq!(
        receipt["human_signoff_status"],
        "unverified_engineering_run_not_track_b_signoff"
    );
    assert!(receipt["tool_io_manifest"]
        .as_array()
        .is_some_and(|m| m.len() >= 2));

    // POST /replay
    let replay_resp = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{thread_id}/replay"),
        &auth_hdr,
        Some(&json!({})),
    )
    .await?;
    assert_eq!(replay_resp.status, 200, "{}", replay_resp.text()?);
    let replay_text = replay_resp.text()?;
    assert!(
        !replay_text.contains(&secret_key),
        "secret leaked in replay"
    );
    let replay = replay_resp.json()?;
    assert_eq!(replay["chain_valid"], true);
    assert!(replay["first_invalid_seq"].is_null());
    assert_eq!(replay["l0_tool_calls"], 2);
    assert_eq!(replay["l1_l2_challenges"], 1);
    assert_eq!(replay["approved_actions"], 1);
    assert_eq!(replay["rejected_actions"], 0);

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn security_regressions_backup_redaction_origin_change_partial_update_locked_discover_and_unified_admin(
) -> TestResult {
    let data_dir = TempDir::new("regressions-data")?;
    let server = spawn_server(Some(data_dir.path().to_path_buf()), None).await?;
    let owner_cookie = setup_owner(server.addr).await?;
    let owner_hdr = [("Cookie", owner_cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;

    let org_secret = format!("sk-org-company-{}", Uuid::new_v4().simple());
    let personal_secret = format!("sk-personal-owner-{}", Uuid::new_v4().simple());

    // 1. Configure org defaults (company model with secret) & lock personal model overrides.
    let org_set = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &owner_hdr,
        Some(&json!({
            "default_language": "zh",
            "default_currency": "CNY",
            "allow_personal_model_override": false,
            "default_model": {
                "provider_mode": "openai_compatible",
                "enabled": true,
                "provider_name": "Company Shared LLM",
                "base_url": format!("http://{mock_addr}/v1"),
                "model": "qwen3-35b-a3b-local",
                "api_key": org_secret
            }
        })),
    )
    .await?;
    assert_eq!(org_set.status, 200, "{}", org_set.text()?);

    // 2. Partial empty `{}` update to `/api/settings/org-defaults` MUST preserve all org defaults & key!
    let org_noop = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &owner_hdr,
        Some(&json!({})),
    )
    .await?;
    assert_eq!(org_noop.status, 200, "{}", org_noop.text()?);
    let org_noop_json = org_noop.json()?;
    assert_eq!(org_noop_json["org_defaults"]["default_language"], "zh");
    assert_eq!(org_noop_json["org_defaults"]["default_currency"], "CNY");
    assert_eq!(
        org_noop_json["org_defaults"]["allow_personal_model_override"],
        false
    );
    assert_eq!(
        org_noop_json["org_defaults"]["default_model"]["api_key_configured"],
        true
    );
    assert_eq!(
        org_noop_json["org_defaults"]["default_model"]["model"],
        "qwen3-35b-a3b-local"
    );

    // 3. Configure personal model with secret for Owner (admins can still override).
    let owner_model_set = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &owner_hdr,
        Some(&json!({
            "preferences": {
                "onboarding_completed": true,
                "default_currency": "USD"
            },
            "model": {
                "provider_mode": "openai_compatible",
                "enabled": true,
                "base_url": format!("http://{mock_addr}/v1"),
                "model": "qwen3-35b-a3b-local",
                "api_key": personal_secret
            }
        })),
    )
    .await?;
    assert_eq!(owner_model_set.status, 200, "{}", owner_model_set.text()?);
    assert_eq!(owner_model_set.json()?["model"]["api_key_configured"], true);
    assert_eq!(
        owner_model_set.json()?["preferences"]["default_currency"],
        "USD"
    );

    // 4. Backup export MUST redact BOTH personal and org API keys while staying SHA-256 valid!
    let backup_resp = http_req(server.addr, "GET", "/api/admin/export", &owner_hdr, None).await?;
    assert_eq!(backup_resp.status, 200, "{}", backup_resp.text()?);
    let backup_text = backup_resp.text()?;
    assert!(
        !backup_text.contains(&org_secret),
        "org default api_key leaked into backup export!"
    );
    assert!(
        !backup_text.contains(&personal_secret),
        "personal api_key leaked into backup export!"
    );
    let bundle: VerifiedBackupBundle = serde_json::from_str(&backup_text)?;
    assert!(bundle.verify_integrity());

    // 5. Changing base_url origin on personal model MUST clear stored api_key!
    let origin_change = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &owner_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "openai_compatible",
                "base_url": "https://other-provider.example.com/v1"
            }
        })),
    )
    .await?;
    assert_eq!(origin_change.status, 200, "{}", origin_change.text()?);
    assert_eq!(origin_change.json()?["model"]["api_key_configured"], false);

    // 6. Invite a Member (Bob) and an Admin (Carol) to verify unified `is_admin`,
    //    atomic combined settings rollback, and locked non-admin 403 on custom URL discovery!
    let bob_invite = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &owner_hdr,
        Some(&json!({ "email": "bob@example.com", "role": "member" })),
    )
    .await?;
    assert_eq!(bob_invite.status, 201);
    let bob_code = bob_invite.json()?["invite"]["code"]
        .as_str()
        .ok_or("bob code")?
        .to_owned();
    let bob_reg = http_req(
        server.addr,
        "POST",
        "/api/auth/register",
        &[],
        Some(&json!({
            "invite_code": bob_code,
            "display_name": "Bob Member",
            "email": "bob@example.com",
            "password": format!("pw-bob-{}", Uuid::new_v4())
        })),
    )
    .await?;
    assert_eq!(bob_reg.status, 201);
    let bob_cookie = extract_cookie(&bob_reg)?;
    let bob_hdr = [("Cookie", bob_cookie.as_str())];

    let carol_invite = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &owner_hdr,
        Some(&json!({ "email": "carol@example.com", "role": "admin" })),
    )
    .await?;
    assert_eq!(carol_invite.status, 201);
    let carol_code = carol_invite.json()?["invite"]["code"]
        .as_str()
        .ok_or("carol code")?
        .to_owned();
    let carol_reg = http_req(
        server.addr,
        "POST",
        "/api/auth/register",
        &[],
        Some(&json!({
            "invite_code": carol_code,
            "display_name": "Carol Admin",
            "email": "carol@example.com",
            "password": format!("pw-carol-{}", Uuid::new_v4())
        })),
    )
    .await?;
    assert_eq!(carol_reg.status, 201);
    let carol_cookie = extract_cookie(&carol_reg)?;
    let carol_hdr = [("Cookie", carol_cookie.as_str())];

    // Unified admin truth across `/api/personal` and `/api/settings` for Owner, Admin, and Member!
    for (label, hdr, expected_admin, expected_override) in [
        ("owner", &owner_hdr, true, true),
        ("admin", &carol_hdr, true, true),
        ("member", &bob_hdr, false, false),
    ] {
        let s_resp = http_req(server.addr, "GET", "/api/settings", hdr, None).await?;
        let p_resp = http_req(server.addr, "GET", "/api/personal", hdr, None).await?;
        assert_eq!(s_resp.status, 200);
        assert_eq!(p_resp.status, 200);
        let s_json = s_resp.json()?;
        let p_json = p_resp.json()?;
        assert_eq!(
            s_json["is_admin"], expected_admin,
            "{label} settings is_admin"
        );
        assert_eq!(
            p_json["is_admin"], expected_admin,
            "{label} personal is_admin"
        );
        assert_eq!(
            s_json["can_override_model"], expected_override,
            "{label} settings can_override_model"
        );
        assert_eq!(
            p_json["can_override_model"], expected_override,
            "{label} personal can_override_model"
        );
    }

    // Atomic combined personal settings: if Bob submits valid preferences + forbidden model override,
    // BOTH MUST fail atomically (preferences MUST NOT be half-applied)!
    let bob_before = http_req(server.addr, "GET", "/api/settings", &bob_hdr, None)
        .await?
        .json()?;
    let bob_atomic_fail = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &bob_hdr,
        Some(&json!({
            "preferences": { "default_currency": "JPY" },
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}")
            }
        })),
    )
    .await?;
    assert_eq!(bob_atomic_fail.status, 403);
    let bob_after = http_req(server.addr, "GET", "/api/settings", &bob_hdr, None)
        .await?
        .json()?;
    assert_eq!(
        bob_after["preferences"]["default_currency"],
        bob_before["preferences"]["default_currency"]
    );

    // Locked non-admin gets 403 on custom URL discovery (`scope: "personal"`),
    // while `scope: "company_default"` STILL succeeds (without leaking org key)!
    let bob_custom_probe = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &bob_hdr,
        Some(&json!({
            "scope": "personal",
            "base_url": format!("http://{mock_addr}/v1")
        })),
    )
    .await?;
    assert_eq!(
        bob_custom_probe.status,
        403,
        "expected 403 on locked non-admin custom URL probe: {}",
        bob_custom_probe.text()?
    );

    let bob_company_probe = http_req(
        server.addr,
        "POST",
        "/api/personal/omlx/discover",
        &bob_hdr,
        Some(&json!({ "scope": "company_default" })),
    )
    .await?;
    assert_eq!(
        bob_company_probe.status,
        200,
        "company_default probe failed: {}",
        bob_company_probe.text()?
    );
    assert!(!bob_company_probe.text()?.contains(&org_secret));
    assert_eq!(bob_company_probe.json()?["reachable"], true);

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn nine_l0_tools_formatted_opc_currency_calendar_approvals_and_pilot_status_work_online_and_offline(
) -> TestResult {
    let server = spawn_server(None, None).await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    let status_resp = http_req(server.addr, "GET", "/api/auth/status", &auth_hdr, None).await?;
    assert_eq!(status_resp.status, 200);
    let owner_id = status_resp.json()?["user"]["id"]
        .as_str()
        .ok_or("missing owner user id")?
        .to_owned();

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local"
            }
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200);

    // 1. Seed an OPC deal with 680_000 minor CNY (= CNY 6,800.00, 100x anti-misread fix!).
    let deal_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/opc/deals",
        &auth_hdr,
        Some(&json!({
            "client_name": "Example Optics Lab",
            "project_title": "Calibration Firmware V2",
            "stage": "active",
            "quoted_minor": 680_000,
            "paid_minor": 200_000,
            "currency": "CNY",
            "notes": "Phase 1 delivery"
        })),
    )
    .await?;
    assert_eq!(deal_resp.status, 201, "{}", deal_resp.text()?);

    // 2. Seed an upcoming calendar event.
    let start_at = (Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let end_at = (Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
    let cal_resp = http_req(
        server.addr,
        "POST",
        "/api/calendar/events",
        &auth_hdr,
        Some(&json!({
            "title": "Q1 Hardware Pilot Sync",
            "description": "Review V4.0 pilot readiness and panel telemetry",
            "start_at": start_at,
            "end_at": end_at
        })),
    )
    .await?;
    assert_eq!(cal_resp.status, 201, "{}", cal_resp.text()?);

    // 3. Seed a pending multi-stage OA approval.
    let tpl_resp = http_req(
        server.addr,
        "GET",
        "/api/approvals/templates",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(tpl_resp.status, 200);
    let tpl_id = tpl_resp.json()?["templates"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|t| t["id"].as_str())
        .unwrap_or("tpl-expense")
        .to_owned();

    let app_resp = http_req(
        server.addr,
        "POST",
        "/api/approvals",
        &auth_hdr,
        Some(&json!({
            "template_id": tpl_id,
            "category": "expense",
            "title": "Thermal Lab Sensor Purchase",
            "fields": { "amount": "CNY 1,200.00" },
            "stages": [
                { "label": "Owner Review", "approver_id": owner_id }
            ]
        })),
    )
    .await?;
    assert_eq!(app_resp.status, 201, "{}", app_resp.text()?);

    // 4. Seed & approve a G0 owner goal so `personal.pilot_status` reports real goal progress + 0 / 217 Track B.
    let _ = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;
    let g0_id = personal_cmd_ok(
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
                "purpose": "Honest V4.0 OPC self-use pilot",
                "criteria": ["Zero unverified sign-off inflation"],
                "effects": ["internal_read"],
                "max_starts": 10,
                "planned_minutes": 120
            }
        }),
    )
    .await?;
    let _ = personal_cmd_l2_approve(
        server.addr,
        &cookie,
        3,
        json!({
            "kind": "goal",
            "input": {
                "type": "approve",
                "id": g0_id,
                "version": 1
            }
        }),
    )
    .await?;

    let create_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({
            "title": "Nine-Tool Verification Thread",
            "max_turns": 8,
            "max_tool_calls": 16
        })),
    )
    .await?;
    assert_eq!(create_resp.status, 201);
    let thread_id = create_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing thread id")?
        .to_owned();

    // Online streaming turn dispatching `personal.opc_overview`, `workspace.list_calendar`,
    // `workspace.list_approvals`, and `personal.pilot_status`.
    let (st, _, _, events) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "CHECK_NINE_TOOLS summarize deals, calendar, approvals, and pilot status" }),
    )
    .await?;
    assert_eq!(st, 200);

    let opc_res = &events
        .iter()
        .find(|e| e.event == "tool_result" && e.data["tool_name"] == "personal.opc_overview")
        .ok_or("missing personal.opc_overview tool_result")?
        .data;
    assert_eq!(opc_res["ok"], true);
    assert_eq!(opc_res["data"]["minor_unit_divisor"], 100);
    assert_eq!(
        opc_res["data"]["deals"][0]["quoted_formatted"],
        "CNY 6,800.00"
    );
    assert_eq!(
        opc_res["data"]["deals"][0]["paid_formatted"],
        "CNY 2,000.00"
    );
    assert_eq!(
        opc_res["data"]["deals"][0]["receivable_formatted"],
        "CNY 4,800.00"
    );

    let cal_res = &events
        .iter()
        .find(|e| e.event == "tool_result" && e.data["tool_name"] == "workspace.list_calendar")
        .ok_or("missing workspace.list_calendar tool_result")?
        .data;
    assert_eq!(cal_res["ok"], true);
    assert_eq!(cal_res["item_count"], 1);
    assert_eq!(
        cal_res["data"]["events"][0]["title"],
        "Q1 Hardware Pilot Sync"
    );

    let app_res = &events
        .iter()
        .find(|e| e.event == "tool_result" && e.data["tool_name"] == "workspace.list_approvals")
        .ok_or("missing workspace.list_approvals tool_result")?
        .data;
    assert_eq!(app_res["ok"], true);
    assert_eq!(app_res["data"]["pending_total"], 1);
    assert_eq!(
        app_res["data"]["approvals"][0]["title"],
        "Thermal Lab Sensor Purchase"
    );
    assert_eq!(
        app_res["data"]["approvals"][0]["awaiting_owner_decision"],
        true
    );

    let pilot_res = &events
        .iter()
        .find(|e| e.event == "tool_result" && e.data["tool_name"] == "personal.pilot_status")
        .ok_or("missing personal.pilot_status tool_result")?
        .data;
    assert_eq!(pilot_res["ok"], true);
    assert_eq!(pilot_res["data"]["goals"]["declared"], 1);
    assert_eq!(pilot_res["data"]["goals"]["approved"], 1);
    assert_eq!(
        pilot_res["data"]["charter_honesty"]["track_b_human_signoff"],
        "0 / 217"
    );
    assert_eq!(
        pilot_res["data"]["charter_honesty"]["engineering_run_is_not_signoff"],
        true
    );

    // Verify system prompt & OpenAI tools array sent to upstream advertise all 9 L0 tools + 1 propose_action
    // and explicitly instruct quoting `*_formatted` currency strings!
    {
        let rec = recorder.lock().map_err(|_| "lock poisoned")?;
        let first_req = rec.requests.first().ok_or("missing recorded request")?;
        let tools_sent = first_req["tools"]
            .as_array()
            .ok_or("missing tools schema")?;
        assert_eq!(
            tools_sent.len(),
            10,
            "expected 9 L0 tools + 1 propose_action"
        );
        let sys_prompt = first_req["messages"][0]["content"]
            .as_str()
            .ok_or("missing system prompt")?;
        assert!(sys_prompt.contains("*_formatted"));
        assert!(sys_prompt.contains("*_minor"));
        assert!(sys_prompt.contains("workspace__list_calendar"));
        assert!(sys_prompt.contains("workspace__list_approvals"));
        assert!(sys_prompt.contains("personal__pilot_status"));
    }

    // Offline deterministic fallback keyword routing for the 3 new tools (ZH + EN keywords).
    let disable_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({ "model": { "enabled": false } })),
    )
    .await?;
    assert_eq!(disable_resp.status, 200);

    let (st_off, _, _, ev_off) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "查看今日日程会议、待办OA审批以及V4.0试点宪章状态" }),
    )
    .await?;
    assert_eq!(st_off, 200);
    for expected_offline_tool in [
        "workspace.list_calendar",
        "workspace.list_approvals",
        "personal.pilot_status",
    ] {
        assert!(
            ev_off
                .iter()
                .any(|e| e.event == "tool_result" && e.data["tool_name"] == expected_offline_tool),
            "offline fallback did not dispatch {expected_offline_tool}: {ev_off:?}"
        );
    }

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn thread_patch_delete_lifecycle_busy_409_and_pending_consent_guards() -> TestResult {
    let server = spawn_server(None, None).await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;

    let cfg_resp = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local"
            }
        })),
    )
    .await?;
    assert_eq!(cfg_resp.status, 200);

    let create_resp = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({ "title": "Initial Lifecycle Thread" })),
    )
    .await?;
    assert_eq!(create_resp.status, 201);
    let thread_id = create_resp.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing thread id")?
        .to_owned();

    // 1. Rename + complete/halt/reopen via PATCH.
    let rename_resp = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "title": "Renamed Pilot Thread" })),
    )
    .await?;
    assert_eq!(rename_resp.status, 200, "{}", rename_resp.text()?);
    assert_eq!(
        rename_resp.json()?["thread"]["title"],
        "Renamed Pilot Thread"
    );

    let complete_resp = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "status": "completed" })),
    )
    .await?;
    assert_eq!(complete_resp.status, 200);
    assert_eq!(complete_resp.json()?["thread"]["status"], "completed");

    // Starting a turn on a completed thread returns 409 Conflict.
    let closed_turn = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{thread_id}/turns"),
        &auth_hdr,
        Some(&json!({ "message": "Should fail while completed" })),
    )
    .await?;
    assert_eq!(closed_turn.status, 409);

    let halt_resp = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "status": "halted" })),
    )
    .await?;
    assert_eq!(halt_resp.status, 200);
    assert_eq!(halt_resp.json()?["thread"]["status"], "halted");

    let reopen_resp = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "status": "active" })),
    )
    .await?;
    assert_eq!(reopen_resp.status, 200);
    assert_eq!(reopen_resp.json()?["thread"]["status"], "active");

    // Invalid empty PATCH or manual `awaiting_consent` status -> 400 Bad Request.
    let empty_patch = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({})),
    )
    .await?;
    assert_eq!(empty_patch.status, 400);

    let bad_status_patch = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "status": "awaiting_consent" })),
    )
    .await?;
    assert_eq!(bad_status_patch.status, 400);

    // 2. Busy 409 Conflict when a streaming turn holds `thread_lock`.
    let slow_addr = server.addr;
    let slow_cookie = cookie.clone();
    let slow_tid = thread_id.clone();
    let slow_turn_handle = tokio::spawn(async move {
        post_sse_turn(
            slow_addr,
            &slow_cookie,
            &slow_tid,
            &json!({ "message": "SLOW_STREAM hold lock briefly" }),
        )
        .await
        .map_err(|e| e.to_string())
    });

    // Wait briefly until the spawned turn acquires `thread_lock` and begins streaming.
    tokio::time::sleep(Duration::from_millis(80)).await;

    let busy_patch = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "title": "Should Conflict While Busy" })),
    )
    .await?;
    assert_eq!(
        busy_patch.status,
        409,
        "expected 409 thread_busy on concurrent PATCH: {}",
        busy_patch.text()?
    );
    assert_eq!(busy_patch.json()?["code"], "thread_busy");

    let busy_delete = http_req(
        server.addr,
        "DELETE",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(
        busy_delete.status,
        409,
        "expected 409 thread_busy on concurrent DELETE: {}",
        busy_delete.text()?
    );
    assert_eq!(busy_delete.json()?["code"], "thread_busy");

    let (slow_status, _, _, slow_events) = slow_turn_handle
        .await?
        .map_err(|e| format!("slow turn error: {e}"))?;
    assert_eq!(slow_status, 200);
    assert!(slow_events.iter().any(|e| e.event == "turn_end"));

    // 3. Pending L1/L2 consent blocks status PATCH and blocks DELETE with 409 Conflict;
    //    rejecting the pending consent allows DELETE to succeed cleanly!
    let (st_prop, _, _, prop_events) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "PROPOSE_REMINDER before delete check" }),
    )
    .await?;
    assert_eq!(st_prop, 200);
    let action_id = prop_events
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing consent_required")?
        .data["action_id"]
        .as_str()
        .ok_or("missing action_id")?
        .to_owned();

    let patch_while_pending = http_req(
        server.addr,
        "PATCH",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        Some(&json!({ "status": "completed" })),
    )
    .await?;
    assert_eq!(
        patch_while_pending.status,
        409,
        "expected 409 on status PATCH with pending consent: {}",
        patch_while_pending.text()?
    );

    let delete_while_pending = http_req(
        server.addr,
        "DELETE",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(
        delete_while_pending.status,
        409,
        "expected 409 on DELETE with pending consent: {}",
        delete_while_pending.text()?
    );

    // Reject pending action -> clears pending consent.
    let reject_resp = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{thread_id}/actions/{action_id}/decision"),
        &auth_hdr,
        Some(&json!({ "decision": "reject", "note": "Clear before deleting thread" })),
    )
    .await?;
    assert_eq!(reject_resp.status, 200);

    // DELETE now succeeds and returns `{ deleted: true, thread_id }`.
    let del_ok = http_req(
        server.addr,
        "DELETE",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(del_ok.status, 200, "{}", del_ok.text()?);
    let del_json = del_ok.json()?;
    assert_eq!(del_json["deleted"], true);
    assert_eq!(del_json["thread_id"], thread_id);

    // Thread is gone -> 404.
    let after_del = http_req(
        server.addr,
        "GET",
        &format!("/api/personal/agent/threads/{thread_id}"),
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(after_del.status, 404);

    // Cordon audit chain records both lifecycle mutations and verifies intact.
    let audit_resp = http_req(server.addr, "GET", "/api/audit", &auth_hdr, None).await?;
    assert_eq!(audit_resp.status, 200);
    let audit_text = audit_resp.text()?;
    assert!(audit_text.contains("personal.agent.thread.update"));
    assert!(audit_text.contains("personal.agent.thread.delete"));
    let verify_resp = http_req(server.addr, "GET", "/api/audit/verify", &auth_hdr, None).await?;
    assert_eq!(verify_resp.status, 200);
    assert_eq!(verify_resp.json()?["valid"], true);

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn guided_v4_pilot_evidence_pack_verifies_digest_live_authority_anchor_zero_track_b_and_zero_secret_leaks(
) -> TestResult {
    let data_dir = TempDir::new("pilot-pack-data")?;
    let authority_dir = TempDir::new("pilot-pack-anchor")?;
    let server = spawn_server(
        Some(data_dir.path().to_path_buf()),
        Some(authority_dir.path().to_path_buf()),
    )
    .await?;
    let cookie = setup_owner(server.addr).await?;
    let auth_hdr = [("Cookie", cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;
    let personal_secret = format!("sk-pilot-personal-{}", Uuid::new_v4().simple());
    let org_secret = format!("sk-pilot-org-{}", Uuid::new_v4().simple());

    // Configure both org-default and personal API keys to prove ZERO secret leakage in evidence pack.
    let org_cfg = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &auth_hdr,
        Some(&json!({
            "default_model": {
                "provider_mode": "openai_compatible",
                "enabled": true,
                "base_url": format!("http://{mock_addr}/v1"),
                "model": "qwen3-35b-a3b-local",
                "api_key": org_secret
            }
        })),
    )
    .await?;
    assert_eq!(org_cfg.status, 200);

    let personal_cfg = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &auth_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local",
                "api_key": personal_secret
            }
        })),
    )
    .await?;
    assert_eq!(personal_cfg.status, 200);

    // Populate detached-anchored OPC + full G0..G5 approved goal chain + Agent Thread turn.
    let _ = personal_cmd_ok(
        server.addr,
        &cookie,
        1,
        json!({ "kind": "inbox", "input": { "type": "open_opc" } }),
    )
    .await?;
    let mut rev: u64 = 2;
    let mut parent: Value = Value::Null;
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
                    "purpose": format!("Anchored V4.0 pilot {level} goal"),
                    "criteria": ["Preserve 0 / 217 Track B truthfulness"],
                    "effects": ["internal_read"],
                    "max_starts": max_starts,
                    "planned_minutes": planned_minutes
                }
            }),
        )
        .await?;
        rev += 1;
        let gid_str = gid.as_str().ok_or("goal uuid")?.to_owned();
        let _ = personal_cmd_l2_approve(
            server.addr,
            &cookie,
            rev,
            json!({
                "kind": "goal",
                "input": {
                    "type": "approve",
                    "id": gid_str,
                    "version": 1
                }
            }),
        )
        .await?;
        rev += 1;
        parent = json!({ "id": gid_str, "version": 1 });
        if level == "g5" {
            g5_id = gid_str;
        }
    }

    let create_thread = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &auth_hdr,
        Some(&json!({
            "title": "Pilot Evidence Thread",
            "goal_key": { "id": g5_id, "version": 1 }
        })),
    )
    .await?;
    assert_eq!(create_thread.status, 201, "{}", create_thread.text()?);
    let thread_id = create_thread.json()?["thread"]["id"]
        .as_str()
        .ok_or("missing thread id")?
        .to_owned();

    let (turn_st, _, _, _) = post_sse_turn(
        server.addr,
        &cookie,
        &thread_id,
        &json!({ "message": "CHECK_OPC_AND_NOTES for pilot pack" }),
    )
    .await?;
    assert_eq!(turn_st, 200);

    // Fetch PilotEvidencePack (`GET /api/personal/pilot/evidence-pack`).
    let pack_resp = http_req(
        server.addr,
        "GET",
        "/api/personal/pilot/evidence-pack",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(pack_resp.status, 200, "{}", pack_resp.text()?);
    assert_eq!(
        pack_resp.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    assert!(!pack_resp.headers.contains_key("content-disposition"));

    let raw_pack = pack_resp.text()?;
    assert!(
        !raw_pack.contains(&personal_secret),
        "personal api_key leaked into pilot evidence pack!"
    );
    assert!(
        !raw_pack.contains(&org_secret),
        "org api_key leaked into pilot evidence pack!"
    );
    assert!(
        !raw_pack.contains("api_key"),
        "unexpected api_key field present in pilot evidence pack!"
    );

    let pack = pack_resp.json()?;
    let digest = pack["pack_digest"]
        .as_str()
        .ok_or("missing pack_digest")?
        .to_owned();
    assert_eq!(digest.len(), 64);
    assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));

    assert_eq!(pack["track_b_signoff_count"], 0);
    assert_eq!(pack["track_b_total_nodes"], 217);
    assert_eq!(
        pack["blocking_gates"],
        json!(["G40-H1 / W164 / C01", "G40-H2 / W165 / C03"])
    );
    assert_eq!(
        pack["human_signoff_status"],
        "unverified_engineering_evidence_pack_not_track_b_signoff"
    );
    assert_eq!(pack["authority_anchor"]["active"], true);
    assert_eq!(pack["authority_anchor"]["detached"], true);
    assert_eq!(
        pack["authority_anchor"]["trust_state"],
        "detached_authority_active"
    );
    assert!(pack["authority_anchor"]["entries"]
        .as_u64()
        .is_some_and(|n| n >= 2));
    assert!(pack["authority_anchor"]["head"]
        .as_str()
        .is_some_and(|h| h.len() == 64));
    assert_eq!(pack["goals"]["declared"], 6);
    assert_eq!(pack["goals"]["approved"], 6);
    assert_eq!(pack["threads"]["total"], 1);
    assert_eq!(pack["threads"]["all_chains_valid"], true);

    // Fetch with `?download=1` -> verifies attachment Content-Disposition AND deterministic `pack_digest`!
    let dl_resp = http_req(
        server.addr,
        "GET",
        "/api/personal/pilot/evidence-pack?download=1",
        &auth_hdr,
        None,
    )
    .await?;
    assert_eq!(dl_resp.status, 200);
    assert_eq!(
        dl_resp.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    assert_eq!(
        dl_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"workdeck-pilot-evidence-pack.json\"")
    );
    assert_eq!(dl_resp.json()?["pack_digest"], digest);

    mock_task.abort();
    Ok(())
}
