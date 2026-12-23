//! End-to-end integration tests spinning up the real `workdeck-server` HTTP + WebSocket router
//! on `127.0.0.1:0`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use telepane_proto::{
    decode_video_frame, encode_video_frame, DisplayRotation, EncodedVideoFrame, VideoCodec,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};
use weir_manifest::sha256_hex;
use workdeck_core::{
    AgentCapabilities, AgentToServer, PanelTelemetry, ServerToAgent, DEMO_PANEL_ID,
    MINIMAL_VALID_JPEG, WIRE_PROTOCOL_VERSION,
};
use workdeck_server::app::{bind_and_prepare, ServerConfig};

struct RunningServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn spawn_test_server() -> Result<RunningServer, Box<dyn std::error::Error>> {
    let config = ServerConfig {
        bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        web_dir: PathBuf::from("nonexistent-web-dir-uses-fallback"),
        demo: true,
        data_dir: None,
        allowed_origins: Vec::new(),
    };
    let (addr, router, listener) = bind_and_prepare(config).await?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(RunningServer { addr, task })
}

struct HttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> Result<HttpResponse, Box<dyn std::error::Error>> {
    let mut stream = TcpStream::connect(addr).await?;
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v)?,
        None => Vec::new(),
    };
    let mut raw_req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if json_body.is_some() {
        raw_req.push_str("Content-Type: application/json\r\n");
    }
    raw_req.push_str("\r\n");

    stream.write_all(raw_req.as_bytes()).await?;
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    stream.flush().await?;

    let mut raw_resp = Vec::new();
    stream.read_to_end(&mut raw_resp).await?;
    let raw_str = String::from_utf8(raw_resp)?;
    let (head, body) = raw_str
        .split_once("\r\n\r\n")
        .ok_or("malformed HTTP response: missing header separator")?;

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

    Ok(HttpResponse {
        status,
        headers,
        body: body.to_string(),
    })
}

fn extract_csp_nonce(csp: &str) -> Option<String> {
    let marker = "'nonce-";
    let start = csp.find(marker)? + marker.len();
    let rest = &csp[start..];
    let end = rest.find('\'')?;
    Some(rest[..end].to_string())
}

#[tokio::test]
async fn e2e_1_security_headers_and_unique_csp_nonce() -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    let r1 = http_request(server.addr, "GET", "/", None).await?;
    let r2 = http_request(server.addr, "GET", "/", None).await?;
    assert_eq!(r1.status, 200);
    assert_eq!(r2.status, 200);

    for r in [&r1, &r2] {
        assert_eq!(
            r.headers.get("x-content-type-options").map(String::as_str),
            Some("nosniff")
        );
        assert_eq!(
            r.headers.get("x-frame-options").map(String::as_str),
            Some("DENY")
        );
        assert_eq!(
            r.headers.get("referrer-policy").map(String::as_str),
            Some("strict-origin-when-cross-origin")
        );
        assert_eq!(
            r.headers
                .get("cross-origin-opener-policy")
                .map(String::as_str),
            Some("same-origin")
        );
        assert_eq!(
            r.headers
                .get("cross-origin-resource-policy")
                .map(String::as_str),
            Some("same-origin")
        );
        assert_eq!(
            r.headers.get("permissions-policy").map(String::as_str),
            Some("camera=(), geolocation=(), microphone=()")
        );
    }

    let csp1 = r1
        .headers
        .get("content-security-policy")
        .ok_or("missing CSP header on response 1")?;
    let csp2 = r2
        .headers
        .get("content-security-policy")
        .ok_or("missing CSP header on response 2")?;

    let nonce1 = extract_csp_nonce(csp1).ok_or("missing nonce in CSP 1")?;
    let nonce2 = extract_csp_nonce(csp2).ok_or("missing nonce in CSP 2")?;
    assert!(!nonce1.is_empty());
    assert_ne!(
        nonce1, nonce2,
        "CSP nonce must be freshly generated per request"
    );
    assert!(r1.body.contains(&nonce1));
    assert!(!r1.body.contains("{{CSP_NONCE}}"));
    assert!(csp1.contains("'strict-dynamic'"));
    assert!(csp1.contains("frame-ancestors 'none'"));
    Ok(())
}

#[tokio::test]
async fn e2e_2_cswsh_rejects_untrusted_and_missing_origin() -> Result<(), Box<dyn std::error::Error>>
{
    let server = spawn_test_server().await?;
    let ws_url = format!("ws://{}/ws/console/{DEMO_PANEL_ID}", server.addr);

    // Cross-origin attacker Origin MUST be rejected with 403 Forbidden.
    let mut evil_req = ws_url.as_str().into_client_request()?;
    evil_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_static("https://evil.example.com"),
    );
    let evil_res = tokio_tungstenite::connect_async(evil_req).await;
    match evil_res {
        Err(WsError::Http(resp)) => assert_eq!(resp.status().as_u16(), 403),
        other => {
            return Err(format!("expected 403 Forbidden for evil Origin, got: {other:?}").into())
        }
    }

    // Missing Origin header MUST also be rejected with 403 Forbidden.
    let missing_req = ws_url.as_str().into_client_request()?;
    let missing_res = tokio_tungstenite::connect_async(missing_req).await;
    match missing_res {
        Err(WsError::Http(resp)) => assert_eq!(resp.status().as_u16(), 403),
        other => {
            return Err(format!("expected 403 Forbidden for missing Origin, got: {other:?}").into())
        }
    }

    // Legitimate same-origin loopback connects cleanly and receives initial panel_state.
    let mut ok_req = ws_url.as_str().into_client_request()?;
    let origin_str = format!("http://{}", server.addr);
    ok_req
        .headers_mut()
        .insert("Origin", HeaderValue::from_str(&origin_str)?);
    let (mut ws, _) = tokio_tungstenite::connect_async(ok_req).await?;
    let first = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("console socket closed before panel_state")??;
    let text = first.into_text()?;
    let ready: Value = serde_json::from_str(text.as_str())?;
    assert_eq!(ready["type"], "panel_state");
    assert_eq!(ready["panel_id"], DEMO_PANEL_ID);
    Ok(())
}

#[tokio::test]
async fn e2e_3_cordon_l0_l2_card_resolve_l3_and_audit_verify(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    // L0 immediate allow
    let l0_resp = http_request(
        server.addr,
        "POST",
        &format!("/api/panels/{DEMO_PANEL_ID}/invoke"),
        Some(&json!({ "action": "panel.health.inspect" })),
    )
    .await?;
    assert_eq!(l0_resp.status, 200);
    let l0_json: Value = serde_json::from_str(&l0_resp.body)?;
    assert_eq!(l0_json["status"], "completed");
    assert_eq!(l0_json["output"]["panel_id"], DEMO_PANEL_ID);

    // L2 requires consent -> emits Workgraph ApprovalRequest card in workspace feed
    let l2_resp = http_request(
        server.addr,
        "POST",
        &format!("/api/panels/{DEMO_PANEL_ID}/invoke"),
        Some(&json!({ "action": "panel.app.restart" })),
    )
    .await?;
    assert_eq!(l2_resp.status, 202);
    let l2_json: Value = serde_json::from_str(&l2_resp.body)?;
    assert_eq!(l2_json["status"], "consent_required");
    assert_eq!(l2_json["card"]["payload"]["kind"], "approval_request");
    let request_id = l2_json["prompt"]["requestId"]
        .as_str()
        .ok_or("missing prompt.requestId")?;

    // Verify ApprovalRequest card was posted to messages feed
    let msgs_resp = http_request(server.addr, "GET", "/api/messages", None).await?;
    assert_eq!(msgs_resp.status, 200);
    let msgs_json: Value = serde_json::from_str(&msgs_resp.body)?;
    let messages = msgs_json["messages"]
        .as_array()
        .ok_or("messages not an array")?;
    assert!(messages.iter().any(|m| {
        m["card"]["payload"]["kind"] == "approval_request"
            && m["card"]["payload"]["action"] == "panel.app.restart"
    }));

    // Resolve consent -> approve & execute
    let resolve_resp = http_request(
        server.addr,
        "POST",
        &format!("/api/consents/{request_id}/resolve"),
        Some(&json!({ "approved": true })),
    )
    .await?;
    assert_eq!(resolve_resp.status, 200);
    let resolve_json: Value = serde_json::from_str(&resolve_resp.body)?;
    assert_eq!(resolve_json["status"], "approved");
    assert_eq!(resolve_json["response"]["output"]["status"], "restarted");

    // L3 hard-denied unconditionally
    let l3_resp = http_request(
        server.addr,
        "POST",
        &format!("/api/panels/{DEMO_PANEL_ID}/invoke"),
        Some(&json!({ "action": "panel.factory.reset" })),
    )
    .await?;
    assert_eq!(l3_resp.status, 403);
    let l3_json: Value = serde_json::from_str(&l3_resp.body)?;
    assert_eq!(l3_json["code"], "forbidden_action");

    // Verify complete SHA-256 hash chain integrity
    let verify_resp = http_request(server.addr, "GET", "/api/audit/verify", None).await?;
    assert_eq!(verify_resp.status, 200);
    let verify_json: Value = serde_json::from_str(&verify_resp.body)?;
    assert_eq!(verify_json["valid"], true);
    assert!(verify_json["entry_count"].as_u64().unwrap_or(0) >= 4);
    Ok(())
}

#[tokio::test]
async fn e2e_4_markdown_import_atomic_patch_and_graph_backlinks(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    let markdown = "# Room 402 Commissioning Notes\n\n## Checklist\n\n- [ ] Verify panel pairing\n\n> Embedded [Panel 402](workgraph://endpoint/panel-room-402)";
    let import_resp = http_request(
        server.addr,
        "POST",
        "/api/docs/import-markdown",
        Some(&json!({
            "id": "doc-room-402",
            "markdown": markdown,
        })),
    )
    .await?;
    assert_eq!(import_resp.status, 201);
    let imported: Value = serde_json::from_str(&import_resp.body)?;
    assert_eq!(imported["uri"], "workgraph://document/doc-room-402");
    assert_eq!(imported["document"]["revision"], 1);

    // Atomic optimistic-concurrency patch checking off b2
    let patch_resp = http_request(
        server.addr,
        "POST",
        "/api/docs/doc-room-402/patch",
        Some(&json!({
            "expected_revision": 1,
            "author": "alice@example.com",
            "summary": "Check off pairing verification",
            "ops": [
                {
                    "op": "toggle_checklist",
                    "block_id": "b2",
                    "checked": true
                }
            ]
        })),
    )
    .await?;
    assert_eq!(patch_resp.status, 200);
    let patched: Value = serde_json::from_str(&patch_resp.body)?;
    assert_eq!(patched["document"]["revision"], 2);
    assert!(patched["markdown"]
        .as_str()
        .unwrap_or("")
        .contains("- [x] Verify panel pairing"));

    // Query WorkspaceGraph backlinks for the embedded panel URI (percent-encoded)
    let links_resp = http_request(
        server.addr,
        "GET",
        "/api/graph/backlinks?uri=workgraph%3A%2F%2Fendpoint%2Fpanel-room-402",
        None,
    )
    .await?;
    assert_eq!(links_resp.status, 200);
    let links: Value = serde_json::from_str(&links_resp.body)?;
    let incoming = links["incoming"]
        .as_array()
        .ok_or("incoming backlinks not an array")?;
    assert!(incoming.contains(&json!("workgraph://document/doc-room-402")));
    Ok(())
}

#[tokio::test]
async fn e2e_5_waybook_triage_sop_suspend_and_resume_with_audit_linkage(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    let start_resp = http_request(
        server.addr,
        "POST",
        &format!("/api/panels/{DEMO_PANEL_ID}/sop/run"),
        Some(&json!({ "sop_id": "android-panel-triage" })),
    )
    .await?;
    assert_eq!(start_resp.status, 200);
    let started: Value = serde_json::from_str(&start_resp.body)?;
    assert_eq!(started["suspended"], true);
    assert_eq!(
        started["trace"]["state"]["suspended"]["step_id"],
        "approve_restart"
    );
    assert_eq!(started["card"]["payload"]["kind"], "sop_progress");

    let run_id = started["trace"]["run_id"]
        .as_str()
        .ok_or("missing SOP run_id")?;

    // Pending SOP list should contain run_id
    let pending_resp = http_request(server.addr, "GET", "/api/sop/pending", None).await?;
    assert_eq!(pending_resp.status, 200);
    let pending: Value = serde_json::from_str(&pending_resp.body)?;
    assert!(pending["pending"]
        .as_array()
        .ok_or("pending not an array")?
        .iter()
        .any(|cp| cp["run_id"] == run_id));

    // Approve & resume at human_gate -> completes restart_app with Cordon audit linkage
    let resume_resp = http_request(
        server.addr,
        "POST",
        &format!("/api/sop/runs/{run_id}/resume"),
        Some(&json!({
            "approved": true,
            "note": "Room 301 confirmed idle before app restart"
        })),
    )
    .await?;
    assert_eq!(resume_resp.status, 200);
    let resumed: Value = serde_json::from_str(&resume_resp.body)?;
    assert_eq!(resumed["suspended"], false);
    assert_eq!(resumed["trace"]["state"], "completed");

    let steps = resumed["trace"]["steps"]
        .as_array()
        .ok_or("steps not an array")?;
    let restart_step = steps
        .iter()
        .find(|s| s["step_id"] == "restart_app")
        .ok_or("missing restart_app step trace")?;
    assert!(restart_step["audit_seq"].as_u64().is_some());
    assert!(restart_step["audit_hash"].as_str().is_some());
    assert!(restart_step["consent_nonce"].as_str().is_some());

    let verify_resp = http_request(server.addr, "GET", "/api/audit/verify", None).await?;
    let verify_json: Value = serde_json::from_str(&verify_resp.body)?;
    assert_eq!(verify_json["valid"], true);
    Ok(())
}

#[tokio::test]
async fn e2e_6_weir_android_ota_verification_valid_downgrade_and_cert_mismatch(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    let demo_resp = http_request(server.addr, "GET", "/api/ota/demo-manifest", None).await?;
    assert_eq!(demo_resp.status, 200);
    let demo_json: Value = serde_json::from_str(&demo_resp.body)?;
    let manifest = demo_json["manifest"].clone();

    // 1. Valid manifest PASS
    let ok_resp = http_request(
        server.addr,
        "POST",
        "/api/ota/verify",
        Some(&json!({
            "manifest": manifest,
            "current_version": "2.0.0",
            "current_version_code": 200,
            "device_sdk": 34,
            "expected_channel": "stable"
        })),
    )
    .await?;
    assert_eq!(ok_resp.status, 200);
    let ok_json: Value = serde_json::from_str(&ok_resp.body)?;
    assert_eq!(ok_json["valid"], true);
    assert_eq!(ok_json["version_code"], 204);

    // 2. versionCode downgrade FAIL
    let down_resp = http_request(
        server.addr,
        "POST",
        "/api/ota/verify",
        Some(&json!({
            "manifest": manifest,
            "current_version": "2.0.0",
            "current_version_code": 205,
            "device_sdk": 34,
            "expected_channel": "stable"
        })),
    )
    .await?;
    assert_eq!(down_resp.status, 200);
    let down_json: Value = serde_json::from_str(&down_resp.body)?;
    assert_eq!(down_json["valid"], false);
    assert_eq!(down_json["code"], "android_version_code_downgrade");

    // 3. Signing cert SHA-256 mismatch FAIL
    let wrong_cert = sha256_hex(b"untrusted-release-cert");
    let cert_resp = http_request(
        server.addr,
        "POST",
        "/api/ota/verify",
        Some(&json!({
            "manifest": manifest,
            "current_version": "2.0.0",
            "current_version_code": 200,
            "device_sdk": 34,
            "expected_channel": "stable",
            "pinned_signing_cert_sha256": wrong_cert
        })),
    )
    .await?;
    assert_eq!(cert_resp.status, 200);
    let cert_json: Value = serde_json::from_str(&cert_resp.body)?;
    assert_eq!(cert_json["valid"], false);
    assert_eq!(cert_json["code"], "android_signing_cert_mismatch");
    Ok(())
}

#[tokio::test]
async fn e2e_7_live_android_agent_and_console_binary_tpvf_relay(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;
    let panel_id = "panel-live-01";

    // 1. Real Android Agent connects to /ws/agent/panel-live-01
    let agent_url = format!("ws://{}/ws/agent/{panel_id}", server.addr);
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_url).await?;

    let hello = AgentToServer::AgentHello {
        protocol_version: WIRE_PROTOCOL_VERSION,
        panel_id: panel_id.into(),
        endpoint_uri: format!("workgraph://endpoint/{panel_id}"),
        room_name: "Conference Room Live 01".into(),
        model: "AndroidPanel-X1".into(),
        manufacturer: "Workdeck".into(),
        android_api_level: 34,
        app_version: "2.0.1".into(),
        version_code: 201,
        auth_token: None,
        capabilities: AgentCapabilities {
            device_owner: true,
            accessibility: true,
            media_projection: true,
            cast_receiver: true,
            native_rust_core: true,
        },
        telemetry: PanelTelemetry {
            battery_pct: 100,
            is_charging: true,
            temperature_c: Some(34.5),
            in_meeting: false,
            active_cast_code: None,
            display_width: 1920,
            display_height: 1080,
            uptime_sec: 120,
        },
    };
    agent_ws
        .send(WsMessage::Text(serde_json::to_string(&hello)?.into()))
        .await?;

    // Receive hello_ack from server
    let ack_msg = tokio::time::timeout(Duration::from_secs(3), agent_ws.next())
        .await?
        .ok_or("agent socket closed before hello_ack")??;
    let ack: ServerToAgent = serde_json::from_str(ack_msg.into_text()?.as_str())?;
    assert!(matches!(
        ack,
        ServerToAgent::HelloAck {
            accepted: true,
            ref panel_id,
            ..
        } if panel_id == "panel-live-01"
    ));

    // Confirm panel-live-01 now appears online in GET /api/panels
    let panels_resp = http_request(server.addr, "GET", "/api/panels", None).await?;
    let panels_json: Value = serde_json::from_str(&panels_resp.body)?;
    assert!(panels_json["panels"]
        .as_array()
        .ok_or("panels not an array")?
        .iter()
        .any(|p| p["panel_id"] == panel_id && p["online"] == true && p["simulated"] == false));

    // 2. Browser Console connects to /ws/console/panel-live-01 with valid loopback Origin
    let console_url = format!("ws://{}/ws/console/{panel_id}", server.addr);
    let mut console_req = console_url.into_client_request()?;
    console_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    let (mut console_ws, _) = tokio_tungstenite::connect_async(console_req).await?;

    let ready_msg = tokio::time::timeout(Duration::from_secs(3), console_ws.next())
        .await?
        .ok_or("console closed before panel_state")??;
    let ready: Value = serde_json::from_str(ready_msg.into_text()?.as_str())?;
    assert_eq!(ready["type"], "panel_state");
    assert_eq!(ready["live_agent_connected"], true);

    // 3. Agent -> Console: relay canonical 40-byte TPVF binary video frame end-to-end
    let outbound_frame = EncodedVideoFrame {
        display_id: 0,
        sequence: 7,
        timestamp_us: 9_876_543,
        width: 1920,
        height: 1080,
        rotation: DisplayRotation::Deg0,
        codec: VideoCodec::Jpeg,
        keyframe: true,
        payload: MINIMAL_VALID_JPEG.to_vec(),
    };
    let wire_packet = encode_video_frame(&outbound_frame)?;
    assert_eq!(&wire_packet[0..4], b"TPVF");
    assert_eq!(wire_packet.len(), 40 + MINIMAL_VALID_JPEG.len());

    agent_ws
        .send(WsMessage::Binary(wire_packet.clone().into()))
        .await?;

    let received_by_console = tokio::time::timeout(Duration::from_secs(3), console_ws.next())
        .await?
        .ok_or("console did not receive binary TPVF frame")??;
    let WsMessage::Binary(console_bytes) = received_by_console else {
        return Err(format!("expected binary TPVF message, got: {received_by_console:?}").into());
    };
    assert_eq!(console_bytes.as_ref(), wire_packet.as_slice());
    let decoded = decode_video_frame(console_bytes.as_ref())?;
    assert_eq!(decoded, outbound_frame);

    // 4. Console -> Agent (wireless casting TO the conference panel): relay canonical TPVF frame
    let cast_frame = EncodedVideoFrame {
        display_id: 0,
        sequence: 99,
        timestamp_us: 12_345_678,
        width: 1280,
        height: 720,
        rotation: DisplayRotation::Deg0,
        codec: VideoCodec::Jpeg,
        keyframe: true,
        payload: MINIMAL_VALID_JPEG.to_vec(),
    };
    let cast_wire = encode_video_frame(&cast_frame)?;
    console_ws
        .send(WsMessage::Binary(cast_wire.clone().into()))
        .await?;

    let received_by_agent = tokio::time::timeout(Duration::from_secs(3), agent_ws.next())
        .await?
        .ok_or("agent did not receive cast binary TPVF frame")??;
    let WsMessage::Binary(agent_bytes) = received_by_agent else {
        return Err(
            format!("expected binary TPVF frame at agent, got: {received_by_agent:?}").into(),
        );
    };
    assert_eq!(agent_bytes.as_ref(), cast_wire.as_slice());
    assert_eq!(decode_video_frame(agent_bytes.as_ref())?, cast_frame);
    Ok(())
}

#[tokio::test]
async fn e2e_8_demo_simulated_panel_console_consent_touch_and_cast(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;
    let console_url = format!("ws://{}/ws/console/{DEMO_PANEL_ID}", server.addr);
    let mut req = console_url.into_client_request()?;
    req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await?;

    // Receive initial panel_state
    let ready_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before ready")??;
    let ready: Value = serde_json::from_str(ready_msg.into_text()?.as_str())?;
    assert_eq!(ready["type"], "panel_state");
    assert_eq!(ready["simulated"], true);

    // 1. Request consent -> awaiting_consent
    ws.send(WsMessage::Text(
        json!({ "type": "request_consent", "reason": "Demo touch test" })
            .to_string()
            .into(),
    ))
    .await?;
    let pending_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before session_update")??;
    let pending: Value = serde_json::from_str(pending_msg.into_text()?.as_str())?;
    assert_eq!(pending["type"], "session_update");
    assert_eq!(pending["state"], "awaiting_consent");

    // 2. Touch BEFORE approval MUST be rejected
    ws.send(WsMessage::Text(
        json!({
            "type": "touch_event",
            "action": "down",
            "pointer_id": 1,
            "x_norm": 0.5,
            "y_norm": 0.5
        })
        .to_string()
        .into(),
    ))
    .await?;
    let blocked_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before touch_rejected")??;
    let blocked: Value = serde_json::from_str(blocked_msg.into_text()?.as_str())?;
    assert_eq!(blocked["type"], "error");
    assert_eq!(blocked["code"], "touch_rejected");

    // 3. Approve demo consent -> emits session_update(active) + binary TPVF frame
    ws.send(WsMessage::Text(
        json!({ "type": "approve_demo_consent" }).to_string().into(),
    ))
    .await?;
    let approved_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before approved")??;
    let approved: Value = serde_json::from_str(approved_msg.into_text()?.as_str())?;
    assert_eq!(approved["type"], "session_update");
    assert_eq!(approved["state"], "active");
    assert_eq!(approved["consent_active"], true);

    let frame_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before TPVF frame")??;
    let WsMessage::Binary(frame_bytes) = frame_msg else {
        return Err("expected binary TPVF frame after approve_demo_consent".into());
    };
    let decoded = decode_video_frame(frame_bytes.as_ref())?;
    assert_eq!(decoded.width, 1280);
    assert_eq!(decoded.height, 720);

    // 4. Touch down succeeds, then revoke_session cancels active touch
    ws.send(WsMessage::Text(
        json!({
            "type": "touch_event",
            "action": "down",
            "pointer_id": 1,
            "x_norm": 0.5,
            "y_norm": 0.5
        })
        .to_string()
        .into(),
    ))
    .await?;
    let upd_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before screen_update")??;
    let upd: Value = serde_json::from_str(upd_msg.into_text()?.as_str())?;
    assert_eq!(upd["type"], "screen_update");
    assert_eq!(upd["screen"]["active_touch_count"], 1);
    let _touch_frame = tokio::time::timeout(Duration::from_secs(3), ws.next()).await?;

    ws.send(WsMessage::Text(
        json!({ "type": "revoke_session", "reason": "Done" })
            .to_string()
            .into(),
    ))
    .await?;
    let rev_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before revoked")??;
    let rev: Value = serde_json::from_str(rev_msg.into_text()?.as_str())?;
    assert_eq!(rev["type"], "session_update");
    assert_eq!(rev["state"], "revoked");
    assert_eq!(rev["consent_active"], false);
    assert_eq!(rev["cancelled_touches"], 1);
    assert_eq!(rev["screen"]["active_touch_count"], 0);

    // 5. Wireless cast start + binary TPVF frame to simulated panel
    ws.send(WsMessage::Text(
        json!({ "type": "start_cast", "presenter_name": "Alice" })
            .to_string()
            .into(),
    ))
    .await?;
    let cast_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before cast_update")??;
    let cast: Value = serde_json::from_str(cast_msg.into_text()?.as_str())?;
    assert_eq!(cast["type"], "cast_update");
    assert_eq!(cast["cast_code"].as_str().map(str::len), Some(6));

    let cast_frame = EncodedVideoFrame {
        display_id: 0,
        sequence: 1,
        timestamp_us: 1000,
        width: 1280,
        height: 720,
        rotation: DisplayRotation::Deg0,
        codec: VideoCodec::Jpeg,
        keyframe: true,
        payload: MINIMAL_VALID_JPEG.to_vec(),
    };
    ws.send(WsMessage::Binary(encode_video_frame(&cast_frame)?.into()))
        .await?;
    let ack_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("closed before cast_frame_ack")??;
    let ack: Value = serde_json::from_str(ack_msg.into_text()?.as_str())?;
    assert_eq!(ack["type"], "cast_frame_ack");
    assert_eq!(ack["sequence"], 1);
    Ok(())
}
