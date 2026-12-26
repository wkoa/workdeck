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
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue as WsHeaderValue;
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

                        if !has_tool_msg && last_user.contains("CHECK_LIST_CHANNELS") {
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [{
                                                    "index": 0,
                                                    "id": "call_channels_1",
                                                    "type": "function",
                                                    "function": {
                                                        "name": "workspace__list_channels",
                                                        "arguments": "{\"include_recent_messages\":true}"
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

                        if last_user.contains("PROPOSE_CALENDAR_EVENT") {
                            let start_at = (Utc::now() + chrono::Duration::hours(5)).to_rfc3339();
                            let end_at = (Utc::now() + chrono::Duration::hours(6)).to_rfc3339();
                            let args = json!({
                                "summary": "Schedule V4.0 Architecture Review",
                                "action": {
                                    "kind": "create_calendar_event",
                                    "title": "V4.0 Architecture Review",
                                    "start_at": start_at,
                                    "end_at": end_at,
                                    "location": "Boardroom East",
                                    "room": "panel-room-301",
                                    "description": "Review 10 L0 tools and 7 governed actions"
                                }
                            })
                            .to_string();
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [{
                                                    "index": 0,
                                                    "id": "call_cal_prop_1",
                                                    "type": "function",
                                                    "function": {
                                                        "name": "propose_action",
                                                        "arguments": args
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

                        if let Some(rest) = last_user.split("PROPOSE_CHANNEL_MSG:").nth(1) {
                            let target_ch = rest.split_whitespace().next().unwrap_or("general");
                            let args = json!({
                                "summary": format!("Post status update to {target_ch}"),
                                "action": {
                                    "kind": "post_channel_message",
                                    "channel_id": target_ch,
                                    "content": "Approved L2 status update from Agent Thread."
                                }
                            })
                            .to_string();
                            let _ = tx
                                .send(Ok(Event::default().data(
                                    json!({
                                        "model": "qwen3-35b-a3b-local",
                                        "choices": [{
                                            "index": 0,
                                            "delta": {
                                                "tool_calls": [{
                                                    "index": 0,
                                                    "id": "call_ch_post_1",
                                                    "type": "function",
                                                    "function": {
                                                        "name": "propose_action",
                                                        "arguments": args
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
    assert!(openapi["paths"]["/api/notifications"]["get"].is_object());
    assert!(openapi["paths"]["/api/docs/{id}/export"]["get"].is_object());
    assert!(openapi["paths"]["/api/calendar/export.ics"]["get"].is_object());
    assert!(openapi["paths"]["/api/drive/folders/{id}"]["patch"].is_object());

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

    // List threads -> confirms all 10 L0 tools advertised.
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
    assert_eq!(tools.len(), 10);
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
        "workspace.list_channels",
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
            11,
            "expected 10 L0 tools + 1 propose_action"
        );
        let sys_prompt = first_req["messages"][0]["content"]
            .as_str()
            .ok_or("missing system prompt")?;
        assert!(sys_prompt.contains("*_formatted"));
        assert!(sys_prompt.contains("*_minor"));
        assert!(sys_prompt.contains("workspace__list_calendar"));
        assert!(sys_prompt.contains("workspace__list_approvals"));
        assert!(sys_prompt.contains("personal__pilot_status"));
        assert!(sys_prompt.contains("workspace__list_channels"));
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

#[tokio::test]
async fn tenth_l0_channels_tool_and_l2_calendar_event_and_channel_message_actions_enforce_private_channel_isolation(
) -> TestResult {
    let server = spawn_server(None, None).await?;
    let alice_cookie = setup_owner(server.addr).await?;
    let alice_hdr = [("Cookie", alice_cookie.as_str())];

    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;

    // Configure company-default model (locking personal overrides for members and opting Alice into company_default)
    // so both Alice (Owner) and Bob (Member) deterministically hit `mock_addr` rather than host port 8000.
    let org_cfg = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &alice_hdr,
        Some(&json!({
            "allow_personal_model_override": false,
            "default_model": {
                "provider_mode": "local_omlx",
                "enabled": true,
                "base_url": format!("http://{mock_addr}"),
                "model": "qwen3-35b-a3b-local"
            }
        })),
    )
    .await?;
    assert_eq!(org_cfg.status, 200);

    let alice_model_cfg = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &alice_hdr,
        Some(&json!({
            "model": {
                "provider_mode": "company_default",
                "enabled": true
            }
        })),
    )
    .await?;
    assert_eq!(alice_model_cfg.status, 200);

    // Invite Member Bob.
    let bob_inv = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &alice_hdr,
        Some(&json!({ "email": "bob@example.com", "role": "member" })),
    )
    .await?;
    assert_eq!(bob_inv.status, 201);
    let bob_code = bob_inv.json()?["invite"]["code"]
        .as_str()
        .ok_or("bob invite code")?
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

    // Alice creates an Alice-only private channel and posts a confidential message,
    // plus posts a visible message in #general.
    let priv_ch_resp = http_req(
        server.addr,
        "POST",
        "/api/channels",
        &alice_hdr,
        Some(&json!({
            "name": "exec-confidential",
            "topic": "Board-only strategy",
            "kind": "private"
        })),
    )
    .await?;
    assert_eq!(priv_ch_resp.status, 201);
    let priv_ch_id = priv_ch_resp.json()?["channel"]["id"]
        .as_str()
        .ok_or("priv channel id")?
        .to_owned();

    let priv_msg = http_req(
        server.addr,
        "POST",
        "/api/messages",
        &alice_hdr,
        Some(&json!({
            "channel": priv_ch_id,
            "body": "TOP_SECRET_EXEC_MEMO_DO_NOT_LEAK"
        })),
    )
    .await?;
    assert_eq!(priv_msg.status, 201);

    let pub_msg = http_req(
        server.addr,
        "POST",
        "/api/messages",
        &alice_hdr,
        Some(&json!({
            "channel": "general",
            "body": "Welcome team to the Q2 sprint!"
        })),
    )
    .await?;
    assert_eq!(pub_msg.status, 201);

    // 1. Alice runs `workspace.list_channels` -> sees BOTH #general and private #exec-confidential.
    let alice_thread = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &alice_hdr,
        Some(&json!({ "title": "Alice Channels & Actions" })),
    )
    .await?
    .json()?["thread"]["id"]
        .as_str()
        .ok_or("alice thread id")?
        .to_owned();

    let (st_a_ch, _, raw_a_ch, ev_a_ch) = post_sse_turn(
        server.addr,
        &alice_cookie,
        &alice_thread,
        &json!({ "message": "CHECK_LIST_CHANNELS" }),
    )
    .await?;
    assert_eq!(st_a_ch, 200);
    assert!(raw_a_ch.contains("exec-confidential"));
    assert!(raw_a_ch.contains("TOP_SECRET_EXEC_MEMO_DO_NOT_LEAK"));
    assert!(ev_a_ch
        .iter()
        .any(|e| e.event == "tool_result" && e.data["tool_name"] == "workspace.list_channels"));

    // 2. Bob runs `workspace.list_channels` -> sees #general, ZERO leakage of #exec-confidential!
    let bob_thread = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &bob_hdr,
        Some(&json!({ "title": "Bob Channel Isolation Thread" })),
    )
    .await?
    .json()?["thread"]["id"]
        .as_str()
        .ok_or("bob thread id")?
        .to_owned();

    let (st_b_ch, _, raw_b_ch, ev_b_ch) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "CHECK_LIST_CHANNELS" }),
    )
    .await?;
    assert_eq!(st_b_ch, 200);
    let bob_ch_res = &ev_b_ch
        .iter()
        .find(|e| e.event == "tool_result" && e.data["tool_name"] == "workspace.list_channels")
        .ok_or("missing bob workspace.list_channels")?
        .data;
    assert_eq!(bob_ch_res["ok"], true);
    assert!(raw_b_ch.contains("Welcome team to the Q2 sprint!"));
    assert!(
        !raw_b_ch.contains("exec-confidential")
            && !raw_b_ch.contains(&priv_ch_id)
            && !raw_b_ch.contains("TOP_SECRET_EXEC_MEMO_DO_NOT_LEAK"),
        "private channel leaked into Bob's workspace.list_channels: {raw_b_ch}"
    );

    // 3. `CreateCalendarEvent` (`L2`) staging + owner approval + single-use replay protection.
    let (st_cal_prop, _, _, ev_cal_prop) = post_sse_turn(
        server.addr,
        &alice_cookie,
        &alice_thread,
        &json!({ "message": "Please PROPOSE_CALENDAR_EVENT" }),
    )
    .await?;
    assert_eq!(st_cal_prop, 200);
    let cal_consent = ev_cal_prop
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing calendar consent_required")?;
    assert_eq!(cal_consent.data["risk_tier"], "L2");
    let cal_action_id = cal_consent.data["action_id"]
        .as_str()
        .ok_or("cal action_id")?
        .to_owned();

    // Verify event does NOT exist before explicit owner approval.
    let events_before =
        http_req(server.addr, "GET", "/api/calendar/events", &alice_hdr, None).await?;
    assert!(!events_before.text()?.contains("V4.0 Architecture Review"));

    let approve_cal = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{alice_thread}/actions/{cal_action_id}/decision"),
        &alice_hdr,
        Some(&json!({ "decision": "approve", "note": "Approved L2 calendar booking" })),
    )
    .await?;
    assert_eq!(approve_cal.status, 200, "{}", approve_cal.text()?);
    let approve_cal_json = approve_cal.json()?;
    assert_eq!(approve_cal_json["action"]["status"], "approved");
    assert!(approve_cal_json["action"]["receipt_ref"]
        .as_str()
        .is_some_and(|r| r.starts_with("calendar_event:")));

    // Re-approving the consumed single-use proposal returns 409 Conflict.
    let replay_cal = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{alice_thread}/actions/{cal_action_id}/decision"),
        &alice_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(replay_cal.status, 409);

    let events_after = http_req(server.addr, "GET", "/api/calendar/events", &alice_hdr, None)
        .await?
        .text()?;
    assert!(events_after.contains("V4.0 Architecture Review"));
    assert!(events_after.contains("Boardroom East"));

    // 4. `PostChannelMessage` (`L2`): allowed on visible #general, DENIED on non-member private channel!
    let (st_pub_post, _, _, ev_pub_post) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "PROPOSE_CHANNEL_MSG:general" }),
    )
    .await?;
    assert_eq!(st_pub_post, 200);
    let pub_post_consent = ev_pub_post
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing post_channel_message consent")?;
    assert_eq!(pub_post_consent.data["risk_tier"], "L2");
    let pub_post_id = pub_post_consent.data["action_id"]
        .as_str()
        .ok_or("pub_post_id")?
        .to_owned();

    // Not posted prior to approval.
    let gen_before = http_req(
        server.addr,
        "GET",
        "/api/messages?channel=general",
        &bob_hdr,
        None,
    )
    .await?;
    assert!(!gen_before
        .text()?
        .contains("Approved L2 status update from Agent Thread."));

    let approve_pub_post = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{bob_thread}/actions/{pub_post_id}/decision"),
        &bob_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(approve_pub_post.status, 200, "{}", approve_pub_post.text()?);
    assert_eq!(approve_pub_post.json()?["action"]["status"], "approved");

    let gen_after = http_req(
        server.addr,
        "GET",
        "/api/messages?channel=general",
        &bob_hdr,
        None,
    )
    .await?;
    assert!(gen_after
        .text()?
        .contains("Approved L2 status update from Agent Thread."));

    // Now Bob attempts `PostChannelMessage` into Alice's private channel `priv_ch_id` -> DENIED!
    let (st_priv_post, _, _, ev_priv_post) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": format!("PROPOSE_CHANNEL_MSG:{priv_ch_id}") }),
    )
    .await?;
    assert_eq!(st_priv_post, 200);
    let priv_post_id = ev_priv_post
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing priv post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("priv_post_id")?
        .to_owned();

    let denied_priv_post = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{bob_thread}/actions/{priv_post_id}/decision"),
        &bob_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(denied_priv_post.status, 200);
    let denied_json = denied_priv_post.json()?;
    assert_eq!(denied_json["action"]["status"], "failed");
    assert_eq!(
        denied_json["action"]["error"],
        "channel not found or inaccessible"
    );

    // P1-02 Anti-Oracle check (both by slug and against nonexistent channels):
    // 1) Attempting to post to Alice's unjoined private channel by name/slug (`#exec-confidential`)
    //    and 2) attempting to post to a completely nonexistent channel MUST BOTH return the exact
    //    same external error string ("channel not found or inaccessible") as exact-ID `priv_ch_id`!
    let (st_priv_slug, _, _, ev_priv_slug) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "PROPOSE_CHANNEL_MSG:#exec-confidential" }),
    )
    .await?;
    assert_eq!(st_priv_slug, 200);
    let priv_slug_id = ev_priv_slug
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing priv slug post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("priv_slug_id")?
        .to_owned();
    let priv_slug_decision = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{bob_thread}/actions/{priv_slug_id}/decision"),
        &bob_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?
    .json()?;
    assert_eq!(priv_slug_decision["action"]["status"], "failed");
    assert_eq!(
        priv_slug_decision["action"]["error"],
        denied_json["action"]["error"]
    );

    let (st_ghost_post, _, _, ev_ghost_post) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "PROPOSE_CHANNEL_MSG:nonexistent-phantom-channel-999" }),
    )
    .await?;
    assert_eq!(st_ghost_post, 200);
    let ghost_post_id = ev_ghost_post
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing ghost post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("ghost_post_id")?
        .to_owned();
    let ghost_decision = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{bob_thread}/actions/{ghost_post_id}/decision"),
        &bob_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?
    .json()?;
    assert_eq!(ghost_decision["action"]["status"], "failed");
    assert_eq!(
        ghost_decision["action"]["error"], denied_json["action"]["error"],
        "external error must be indistinguishable between unknown and unjoined private channels"
    );

    // P1-01 Empty normalized slug (`###`) & ambiguous non-ID channel target checks:
    let (st_empty_slug, _, _, ev_empty_slug) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "PROPOSE_CHANNEL_MSG:###" }),
    )
    .await?;
    assert_eq!(st_empty_slug, 200);
    let empty_slug_act_id = ev_empty_slug
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing empty slug post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("empty_slug_act_id")?
        .to_owned();
    let empty_slug_decision = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{bob_thread}/actions/{empty_slug_act_id}/decision"),
        &bob_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?
    .json()?;
    assert_eq!(empty_slug_decision["action"]["status"], "failed");
    assert!(
        empty_slug_decision["action"]["error"]
            .as_str()
            .is_some_and(|e| e.contains("non-empty channel name or id")),
        "expected empty normalized slug rejection, got: {empty_slug_decision}"
    );

    // Create a DM visible to Bob and rename its display name to `#general`, creating two visible
    // channels matching non-ID `#general`; posting to `#general` MUST fail closed as ambiguous!
    let alice_id = http_req(server.addr, "GET", "/api/auth/status", &alice_hdr, None)
        .await?
        .json()?["user"]["id"]
        .as_str()
        .ok_or("alice id")?
        .to_owned();
    let dm_resp = http_req(
        server.addr,
        "POST",
        "/api/channels/dm",
        &bob_hdr,
        Some(&json!({ "target_user_id": alice_id })),
    )
    .await?;
    assert_eq!(dm_resp.status, 200);
    let dm_id = dm_resp.json()?["channel"]["id"]
        .as_str()
        .ok_or("dm_id")?
        .to_owned();
    let rename_dm = http_req(
        server.addr,
        "PATCH",
        &format!("/api/channels/{dm_id}"),
        &bob_hdr,
        Some(&json!({ "name": "#general" })),
    )
    .await?;
    assert_eq!(rename_dm.status, 200);

    let (st_ambig, _, _, ev_ambig) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "PROPOSE_CHANNEL_MSG:#general" }),
    )
    .await?;
    assert_eq!(st_ambig, 200);
    let ambig_post_id = ev_ambig
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing ambiguous post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("ambig_post_id")?
        .to_owned();
    let ambig_decision = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{bob_thread}/actions/{ambig_post_id}/decision"),
        &bob_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?
    .json()?;
    assert_eq!(ambig_decision["action"]["status"], "failed");
    assert!(
        ambig_decision["action"]["error"]
            .as_str()
            .is_some_and(|e| e.contains("ambiguous channel target")),
        "expected ambiguous channel target rejection, got: {ambig_decision}"
    );
    // Restore DM name so `#general` is unique again for step 5 below.
    let _ = http_req(
        server.addr,
        "PATCH",
        &format!("/api/channels/{dm_id}"),
        &bob_hdr,
        Some(&json!({ "name": "DM: Alice & Bob" })),
    )
    .await?;

    // Private channel remains untouched (only Alice's original 1 message exists).
    let priv_msgs = http_req(
        server.addr,
        "GET",
        &format!("/api/messages?channel={priv_ch_id}"),
        &alice_hdr,
        None,
    )
    .await?
    .json()?;
    assert_eq!(priv_msgs["messages"].as_array().map(Vec::len), Some(1));

    // Verify Cordon SHA-256 audit chain recorded `AuditOutcome::Denied` with exact server-side
    // reason `private_or_direct_channel_not_member` strictly twice (exact-ID `priv_ch_id` and
    // slug `#exec-confidential`) and NOT for `nonexistent-phantom-channel-999`!
    let audit_entries = http_req(server.addr, "GET", "/api/audit", &alice_hdr, None)
        .await?
        .json()?;
    let entries_arr = audit_entries["entries"]
        .as_array()
        .cloned()
        .or_else(|| audit_entries.as_array().cloned())
        .unwrap_or_default();
    let denied_priv_audit_count = entries_arr
        .iter()
        .filter(|entry| {
            entry["action"] == "personal.agent.action.approve"
                && entry["outcome"]["denied"]["reason"] == "private_or_direct_channel_not_member"
        })
        .count();
    assert_eq!(
        denied_priv_audit_count, 2,
        "expected exactly 2 AuditOutcome::Denied(private_or_direct_channel_not_member) entries in Cordon audit: {entries_arr:?}"
    );
    let audit_verify_resp =
        http_req(server.addr, "GET", "/api/audit/verify", &alice_hdr, None).await?;
    assert_eq!(audit_verify_resp.json()?["valid"], true);

    // 5. WebSocket broadcast suppression test:
    //    Connect non-member Bob to `/ws/workspace`. When Alice approves `PostChannelMessage`
    //    into her private channel `priv_ch_id`, Bob's WS MUST NOT receive a `message_created`
    //    broadcast; when Alice approves `PostChannelMessage` into public `#general`, Bob's WS
    //    DOES receive the `message_created` broadcast!
    let ws_url = format!("ws://{}/ws/workspace", server.addr);
    let mut bob_ws_req = ws_url.as_str().into_client_request()?;
    bob_ws_req.headers_mut().insert(
        "Origin",
        WsHeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    bob_ws_req
        .headers_mut()
        .insert("Cookie", WsHeaderValue::from_str(&bob_cookie)?);
    let (mut bob_ws, _) = tokio_tungstenite::connect_async(bob_ws_req).await?;

    // Drain initial presence/hello frames briefly.
    while let Ok(Some(_)) = tokio::time::timeout(Duration::from_millis(60), bob_ws.next()).await {}

    // Alice stages & approves `PostChannelMessage` into her private channel `priv_ch_id`.
    let (st_a_priv, _, _, ev_a_priv) = post_sse_turn(
        server.addr,
        &alice_cookie,
        &alice_thread,
        &json!({ "message": format!("PROPOSE_CHANNEL_MSG:{priv_ch_id}") }),
    )
    .await?;
    assert_eq!(st_a_priv, 200);
    let a_priv_act_id = ev_a_priv
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing alice priv post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("a_priv_act_id")?
        .to_owned();
    let app_a_priv = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{alice_thread}/actions/{a_priv_act_id}/decision"),
        &alice_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(app_a_priv.status, 200);
    assert_eq!(app_a_priv.json()?["action"]["status"], "approved");

    // Then Alice stages & approves `PostChannelMessage` into public `#general`.
    let (st_a_pub, _, _, ev_a_pub) = post_sse_turn(
        server.addr,
        &alice_cookie,
        &alice_thread,
        &json!({ "message": "PROPOSE_CHANNEL_MSG:general" }),
    )
    .await?;
    assert_eq!(st_a_pub, 200);
    let a_pub_act_id = ev_a_pub
        .iter()
        .find(|e| e.event == "consent_required")
        .ok_or("missing alice pub post consent")?
        .data["action_id"]
        .as_str()
        .ok_or("a_pub_act_id")?
        .to_owned();
    let app_a_pub = http_req(
        server.addr,
        "POST",
        &format!("/api/personal/agent/threads/{alice_thread}/actions/{a_pub_act_id}/decision"),
        &alice_hdr,
        Some(&json!({ "decision": "approve" })),
    )
    .await?;
    assert_eq!(app_a_pub.status, 200);
    assert_eq!(app_a_pub.json()?["action"]["status"], "approved");

    // Collect WS frames received by Bob: Bob MUST receive the public `#general` `message_created`
    // and ZERO `message_created` frames referencing `priv_ch_id` or `exec-confidential`!
    let mut saw_public_ws_broadcast = false;
    while let Ok(Some(Ok(frame))) =
        tokio::time::timeout(Duration::from_millis(250), bob_ws.next()).await
    {
        if let Ok(txt) = frame.into_text() {
            let parsed: Value = serde_json::from_str(txt.as_str()).unwrap_or(Value::Null);
            if parsed["type"] == "message_created" {
                let ch = parsed["channel"].as_str().unwrap_or("");
                assert_ne!(
                    ch, priv_ch_id,
                    "private channel message leaked over global WS broadcast: {parsed}"
                );
                assert!(
                    !txt.contains("exec-confidential") && !txt.contains(&priv_ch_id),
                    "private channel metadata leaked over WS: {txt}"
                );
                if ch.contains("general") {
                    saw_public_ws_broadcast = true;
                }
            }
        }
    }
    assert!(
        saw_public_ws_broadcast,
        "expected public channel message_created broadcast over /ws/workspace"
    );

    // Offline deterministic fallback dispatches `workspace.list_channels` on channel/频道 keywords.
    let _ = http_req(
        server.addr,
        "POST",
        "/api/settings/org-defaults",
        &alice_hdr,
        Some(&json!({ "default_model": { "enabled": false } })),
    )
    .await?;
    let (st_off, _, raw_off, ev_off) = post_sse_turn(
        server.addr,
        &bob_cookie,
        &bob_thread,
        &json!({ "message": "查看我的团队频道与最新消息" }),
    )
    .await?;
    assert_eq!(st_off, 200);
    assert!(ev_off
        .iter()
        .any(|e| e.event == "tool_result" && e.data["tool_name"] == "workspace.list_channels"));
    assert!(!raw_off.contains("exec-confidential"));

    mock_task.abort();
    Ok(())
}

#[tokio::test]
async fn office_endpoints_notifications_isolation_doc_markdown_export_calendar_ics_and_drive_folder_rename(
) -> TestResult {
    let server = spawn_server(None, None).await?;
    let alice_cookie = setup_owner(server.addr).await?;
    let alice_hdr = [("Cookie", alice_cookie.as_str())];

    let alice_id = http_req(server.addr, "GET", "/api/auth/status", &alice_hdr, None)
        .await?
        .json()?["user"]["id"]
        .as_str()
        .ok_or("alice id")?
        .to_owned();

    // Register Member Bob and Admin Carol.
    let bob_code = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &alice_hdr,
        Some(&json!({ "email": "bob@example.com", "role": "member" })),
    )
    .await?
    .json()?["invite"]["code"]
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
    let bob_cookie = extract_cookie(&bob_reg)?;
    let bob_hdr = [("Cookie", bob_cookie.as_str())];

    let carol_code = http_req(
        server.addr,
        "POST",
        "/api/org/invites",
        &alice_hdr,
        Some(&json!({ "email": "carol@example.com", "role": "admin" })),
    )
    .await?
    .json()?["invite"]["code"]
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
    let carol_cookie = extract_cookie(&carol_reg)?;
    let carol_hdr = [("Cookie", carol_cookie.as_str())];

    // --- 1. Unified Notifications (`GET /api/notifications`) & strict owner/channel isolation ---
    let recorder = Arc::new(Mutex::new(StreamMockRecorder::default()));
    let (mock_addr, mock_task) = spawn_streaming_agent_mock(Arc::clone(&recorder)).await?;
    let _ = http_req(
        server.addr,
        "POST",
        "/api/settings/personal",
        &alice_hdr,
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

    // (a) OA approval awaiting Alice
    let tpl_id = http_req(
        server.addr,
        "GET",
        "/api/approvals/templates",
        &alice_hdr,
        None,
    )
    .await?
    .json()?["templates"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|t| t["id"].as_str())
        .unwrap_or("tpl-expense")
        .to_owned();
    let _ = http_req(
        server.addr,
        "POST",
        "/api/approvals",
        &bob_hdr,
        Some(&json!({
            "template_id": tpl_id,
            "category": "expense",
            "title": "Oscilloscope Probe Reimbursement",
            "stages": [{ "label": "Owner Approval", "approver_id": alice_id }]
        })),
    )
    .await?;

    // (b) Due personal reminder for Alice
    let _ = http_req(
        server.addr,
        "POST",
        "/api/personal/reminders",
        &alice_hdr,
        Some(&json!({
            "title": "Alice Private Tax Filing Reminder",
            "due_at": (Utc::now() - chrono::Duration::minutes(15)).to_rfc3339(),
            "recurrence": "once"
        })),
    )
    .await?;

    // (c) Pending L2 agent consent on Alice's thread
    let alice_tid = http_req(
        server.addr,
        "POST",
        "/api/personal/agent/threads",
        &alice_hdr,
        Some(&json!({ "title": "Alice Notification Consent Thread" })),
    )
    .await?
    .json()?["thread"]["id"]
        .as_str()
        .ok_or("alice tid")?
        .to_owned();
    let _ = post_sse_turn(
        server.addr,
        &alice_cookie,
        &alice_tid,
        &json!({ "message": "PROPOSE_CALENDAR_EVENT" }),
    )
    .await?;

    // (d) Unread mail sent from Bob to Alice
    let _ = http_req(
        server.addr,
        "POST",
        "/api/mail/send",
        &bob_hdr,
        Some(&json!({
            "to": ["alice@example.com"],
            "subject": "Confidential Vendor Quote For Alice",
            "body": "Please review attached BOM pricing."
        })),
    )
    .await?;

    // (e) Public @alice mention in #general + private @bob mention in Alice-only private channel
    let _ = http_req(
        server.addr,
        "POST",
        "/api/messages",
        &bob_hdr,
        Some(&json!({
            "channel": "general",
            "body": "Hi @alice ready for deployment review!"
        })),
    )
    .await?;
    let secret_ch_id = http_req(
        server.addr,
        "POST",
        "/api/channels",
        &alice_hdr,
        Some(&json!({
            "name": "board-only-room",
            "kind": "private"
        })),
    )
    .await?
    .json()?["channel"]["id"]
        .as_str()
        .ok_or("secret_ch_id")?
        .to_owned();
    let _ = http_req(
        server.addr,
        "POST",
        "/api/messages",
        &alice_hdr,
        Some(&json!({
            "channel": secret_ch_id,
            "body": "Private review mentioning @bob that Bob must NEVER see"
        })),
    )
    .await?;

    let alice_notif_1 =
        http_req(server.addr, "GET", "/api/notifications", &alice_hdr, None).await?;
    assert_eq!(alice_notif_1.status, 200);
    assert_eq!(
        alice_notif_1
            .headers
            .get("cache-control")
            .map(String::as_str),
        Some("private, no-store")
    );
    let feed_a1 = alice_notif_1.json()?;
    assert!(feed_a1["counts"]["approvals"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(feed_a1["counts"]["reminders"], 1);
    assert_eq!(feed_a1["counts"]["agent_consents"], 1);
    assert!(feed_a1["counts"]["unread_mail"].as_u64().unwrap_or(0) >= 1);
    assert!(feed_a1["counts"]["mentions"].as_u64().unwrap_or(0) >= 1);

    // Read-only guarantee: fetching `/api/notifications` again does NOT consume or mark read!
    let feed_a2 = http_req(server.addr, "GET", "/api/notifications", &alice_hdr, None)
        .await?
        .json()?;
    assert_eq!(feed_a1["total_unread"], feed_a2["total_unread"]);
    assert_eq!(feed_a1["counts"], feed_a2["counts"]);

    // Bob's notification feed contains ZERO Alice private data and ZERO private-channel @bob mentions!
    let bob_notif_resp = http_req(server.addr, "GET", "/api/notifications", &bob_hdr, None).await?;
    assert_eq!(bob_notif_resp.status, 200);
    let bob_notif_raw = bob_notif_resp.text()?;
    assert!(!bob_notif_raw.contains("Alice Private Tax Filing Reminder"));
    assert!(!bob_notif_raw.contains("Schedule V4.0 Architecture Review"));
    assert!(!bob_notif_raw.contains("Confidential Vendor Quote For Alice"));
    assert!(!bob_notif_raw.contains("Private review mentioning @bob"));
    assert!(!bob_notif_raw.contains(&secret_ch_id));

    // --- 2. Markdown Document Export (`GET /api/docs/{id}/export`) ---
    let import_doc = http_req(
        server.addr,
        "POST",
        "/api/docs/import-markdown",
        &alice_hdr,
        Some(&json!({
            "id": "doc-q2-plan",
            "markdown": "# 2027 季度规划 / Architecture; \"Draft\"\n\n- Clean-room Agent Thread\n- Zero innerHTML\n"
        })),
    )
    .await?;
    assert_eq!(import_doc.status, 201, "{}", import_doc.text()?);

    let doc_export = http_req(
        server.addr,
        "GET",
        "/api/docs/doc-q2-plan/export",
        &alice_hdr,
        None,
    )
    .await?;
    assert_eq!(doc_export.status, 200);
    assert_eq!(
        doc_export.headers.get("content-type").map(String::as_str),
        Some("text/markdown; charset=utf-8")
    );
    assert_eq!(
        doc_export
            .headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );
    assert_eq!(
        doc_export.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    let doc_cd = doc_export
        .headers
        .get("content-disposition")
        .ok_or("missing doc Content-Disposition")?;
    assert!(
        doc_cd.starts_with("attachment; filename=\"") && doc_cd.contains("filename*=UTF-8''"),
        "unexpected Content-Disposition: {doc_cd}"
    );
    assert!(
        doc_cd.contains("%E5%AD%A3%E5%BA%A6%E8%A7%84%E5%88%92"),
        "expected RFC 5987 UTF-8 encoded CJK title in Content-Disposition: {doc_cd}"
    );
    assert!(doc_export.text()?.contains("Clean-room Agent Thread"));

    // Workspace member Bob can export shared workspace doc (200 + private, no-store);
    // unauthenticated caller gets 401 + private, no-store; missing doc gets 404 + private, no-store.
    let bob_doc_export = http_req(
        server.addr,
        "GET",
        "/api/docs/doc-q2-plan/export",
        &bob_hdr,
        None,
    )
    .await?;
    assert_eq!(bob_doc_export.status, 200);
    assert_eq!(
        bob_doc_export
            .headers
            .get("cache-control")
            .map(String::as_str),
        Some("private, no-store")
    );

    for (method, err_path, body_opt, expected_unauth) in [
        ("GET", "/api/notifications", None, 401_u16),
        ("GET", "/api/docs/doc-q2-plan/export", None, 401_u16),
        ("GET", "/api/calendar/export.ics", None, 401_u16),
        (
            "PATCH",
            "/api/drive/folders/nonexistent",
            Some(json!({ "name": "X" })),
            401_u16,
        ),
    ] {
        let unauth_resp = http_req(server.addr, method, err_path, &[], body_opt.as_ref()).await?;
        assert_eq!(unauth_resp.status, expected_unauth, "{method} {err_path}");
        assert_eq!(
            unauth_resp.headers.get("cache-control").map(String::as_str),
            Some("private, no-store"),
            "missing private, no-store on 401 for {method} {err_path}"
        );
    }

    let missing_doc_export = http_req(
        server.addr,
        "GET",
        "/api/docs/does-not-exist/export",
        &alice_hdr,
        None,
    )
    .await?;
    assert_eq!(missing_doc_export.status, 404);
    assert_eq!(
        missing_doc_export
            .headers
            .get("cache-control")
            .map(String::as_str),
        Some("private, no-store")
    );

    // Hostile document title with `../`, `\"`, `;`, `\\`, and `\r\n` injection attempt via patch
    // MUST produce a clean single-line injection-free Content-Disposition header!
    let hostile_import = http_req(
        server.addr,
        "POST",
        "/api/docs/import-markdown",
        &alice_hdr,
        Some(&json!({
            "id": "doc-hostile-title",
            "markdown": "# ../etc/passwd; \"evil\" \\backslash\n\nBody text\n"
        })),
    )
    .await?;
    assert_eq!(hostile_import.status, 201);
    let hostile_doc = hostile_import.json()?;
    let h1_block_id = hostile_doc["blocks"][0]["id"]
        .as_str()
        .ok_or("missing h1 block id")?
        .to_owned();
    let _ = http_req(
        server.addr,
        "POST",
        "/api/docs/doc-hostile-title/patch",
        &alice_hdr,
        Some(&json!({
            "expected_revision": hostile_doc["revision"],
            "author": "alice@example.com",
            "summary": "Test hostile heading characters",
            "ops": [{
                "op": "replace_block",
                "block_id": h1_block_id,
                "block": {
                    "id": h1_block_id,
                    "kind": {
                        "type": "heading",
                        "level": 1,
                        "text": "../etc/passwd\r\nX-Injected: pwn; \"quoted\" \\slash"
                    }
                }
            }]
        })),
    )
    .await?;

    let hostile_export = http_req(
        server.addr,
        "GET",
        "/api/docs/doc-hostile-title/export",
        &alice_hdr,
        None,
    )
    .await?;
    assert_eq!(hostile_export.status, 200);
    assert!(
        !hostile_export.headers.contains_key("x-injected"),
        "CRLF header injection occurred!"
    );
    let hostile_cd = hostile_export
        .headers
        .get("content-disposition")
        .ok_or("missing hostile Content-Disposition")?;
    assert!(!hostile_cd.contains('\r') && !hostile_cd.contains('\n'));
    assert!(!hostile_cd.contains(".."));
    assert!(!hostile_cd.contains('\\'));
    assert!(!hostile_cd.contains('/'));
    assert_eq!(
        hostile_cd.matches('"').count(),
        2,
        "only the two filename=\"...\" delimiter quotes may appear: {hostile_cd}"
    );
    assert_eq!(
        hostile_cd.matches(';').count(),
        2,
        "only the two Content-Disposition parameter semicolons may appear: {hostile_cd}"
    );

    // --- 3. Batch Calendar RFC 5545 Export (`GET /api/calendar/export.ics`) ---
    let start_ics = (Utc::now() + chrono::Duration::hours(10)).to_rfc3339();
    let end_ics = (Utc::now() + chrono::Duration::hours(11)).to_rfc3339();
    let _ = http_req(
        server.addr,
        "POST",
        "/api/calendar/events",
        &alice_hdr,
        Some(&json!({
            "title": "季度评审, Phase 2; Hardware\\Firmware",
            "description": "Line 1 agenda\nLine 2 checklist, items; notes",
            "start_at": start_ics,
            "end_at": end_ics
        })),
    )
    .await?;

    let ics_export = http_req(
        server.addr,
        "GET",
        "/api/calendar/export.ics",
        &alice_hdr,
        None,
    )
    .await?;
    assert_eq!(ics_export.status, 200);
    assert_eq!(
        ics_export.headers.get("content-type").map(String::as_str),
        Some("text/calendar; charset=utf-8")
    );
    assert_eq!(
        ics_export
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"workdeck-calendar.ics\"")
    );
    assert_eq!(
        ics_export
            .headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );
    assert_eq!(
        ics_export.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    let ics_text = ics_export.text()?;
    assert!(ics_text.starts_with("BEGIN:VCALENDAR\r\n"));
    assert!(ics_text.ends_with("END:VCALENDAR\r\n"));
    assert!(ics_text.contains("BEGIN:VEVENT\r\n"));
    for physical_line in ics_text.split("\r\n") {
        assert!(
            physical_line.len() <= 75,
            "RFC 5545 line exceeded 75 UTF-8 octets ({}): {physical_line}",
            physical_line.len()
        );
    }

    // --- 4. Drive Folder Rename (`PATCH /api/drive/folders/{id}`) & Personal Folder Isolation ---
    let company_folder = http_req(
        server.addr,
        "POST",
        "/api/drive/folders",
        &alice_hdr,
        Some(&json!({
            "name": "Initial Hardware Specs",
            "scope": "company"
        })),
    )
    .await?;
    assert_eq!(company_folder.status, 201);
    let company_fid = company_folder.json()?["folder"]["id"]
        .as_str()
        .ok_or("company folder id")?
        .to_owned();

    let renamed_company = http_req(
        server.addr,
        "PATCH",
        &format!("/api/drive/folders/{company_fid}"),
        &bob_hdr,
        Some(&json!({ "name": "Renamed Hardware Specs 2027" })),
    )
    .await?;
    assert_eq!(renamed_company.status, 200, "{}", renamed_company.text()?);
    assert_eq!(
        renamed_company.json()?["folder"]["name"],
        "Renamed Hardware Specs 2027"
    );

    // Invalid empty/control-char name -> 400.
    let bad_rename = http_req(
        server.addr,
        "PATCH",
        &format!("/api/drive/folders/{company_fid}"),
        &alice_hdr,
        Some(&json!({ "name": "   " })),
    )
    .await?;
    assert_eq!(bad_rename.status, 400);

    // Personal folder owner boundary: neither Member Bob nor Admin Carol can rename Alice's Personal folder.
    let alice_personal_folder = http_req(
        server.addr,
        "POST",
        "/api/drive/folders",
        &alice_hdr,
        Some(&json!({
            "name": "Alice Private Vault",
            "scope": "personal"
        })),
    )
    .await?;
    assert_eq!(alice_personal_folder.status, 201);
    let personal_fid = alice_personal_folder.json()?["folder"]["id"]
        .as_str()
        .ok_or("personal folder id")?
        .to_owned();

    let bob_hijack = http_req(
        server.addr,
        "PATCH",
        &format!("/api/drive/folders/{personal_fid}"),
        &bob_hdr,
        Some(&json!({ "name": "Bob Hijack" })),
    )
    .await?;
    assert_eq!(bob_hijack.status, 403);

    let carol_hijack = http_req(
        server.addr,
        "PATCH",
        &format!("/api/drive/folders/{personal_fid}"),
        &carol_hdr,
        Some(&json!({ "name": "Admin Hijack" })),
    )
    .await?;
    assert_eq!(carol_hijack.status, 403);

    let alice_own_rename = http_req(
        server.addr,
        "PATCH",
        &format!("/api/drive/folders/{personal_fid}"),
        &alice_hdr,
        Some(&json!({ "name": "Alice Private Vault V4" })),
    )
    .await?;
    assert_eq!(alice_own_rename.status, 200);
    assert_eq!(
        alice_own_rename.json()?["folder"]["name"],
        "Alice Private Vault V4"
    );

    let audit_verify = http_req(server.addr, "GET", "/api/audit/verify", &alice_hdr, None).await?;
    assert_eq!(audit_verify.status, 200);
    assert_eq!(audit_verify.json()?["valid"], true);

    mock_task.abort();
    Ok(())
}
