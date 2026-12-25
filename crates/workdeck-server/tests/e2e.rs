//! End-to-end integration tests spinning up the real `workdeck-server` HTTP + WebSocket router
//! on `127.0.0.1:0`.

mod v2;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::http::HeaderMap as AxumHeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD};
use base64::Engine as _;
use chrono::{Duration as ChronoDuration, Utc};
use cordon_mcp::{CONSENT_REQUIRED_ERROR_CODE, PERMISSION_DENIED_ERROR_CODE};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use telepane_proto::{
    decode_video_frame, encode_video_frame, DisplayRotation, EncodedVideoFrame, VideoCodec,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};
use uuid::Uuid;
use weir_manifest::sha256_hex;
use workdeck_core::{
    hmac_sha256_hex, verify_webhook_signature, AgentCapabilities, AgentToServer, PanelTelemetry,
    ServerToAgent, DEMO_PANEL_ID, MINIMAL_VALID_JPEG, WIRE_PROTOCOL_VERSION,
};
use workdeck_server::app::{bind_and_prepare, ServerConfig};
use workdeck_server::auth::DEMO_USER_PASSWORD;
use workdeck_server::realtime::MAX_SDP_BYTES;
use workdeck_storage::{generate_totp_code, TotpSecret, VerifiedBackupBundle};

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
        authority_dir: None,
        allowed_origins: Vec::new(),
        allow_local_webhooks: false,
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
            Some("same-origin-allow-popups")
        );
        assert_eq!(
            r.headers
                .get("cross-origin-resource-policy")
                .map(String::as_str),
            Some("same-origin")
        );
        assert_eq!(
            r.headers.get("permissions-policy").map(String::as_str),
            Some("camera=(self), microphone=(self), display-capture=(self), geolocation=()")
        );
        assert!(
            !r.headers.contains_key("strict-transport-security"),
            "HSTS must not be emitted on plain HTTP requests"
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

// ---------------------------------------------------------------------------
// Extended E2E Helpers & Tests (Auth, Persistence, Office Suite, Copilot, MCP,
// Realtime Workspace Bus & Multi-Party WebRTC Meeting Signaling)
// ---------------------------------------------------------------------------

struct TempDataDir {
    path: PathBuf,
}

impl TempDataDir {
    fn new(prefix: &str) -> Result<Self, std::io::Error> {
        let path = std::env::temp_dir().join(format!("workdeck-e2e-{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDataDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

async fn spawn_server_with_config(
    demo: bool,
    data_dir: Option<PathBuf>,
) -> Result<RunningServer, Box<dyn std::error::Error>> {
    let config = ServerConfig {
        bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        web_dir: PathBuf::from("nonexistent-web-dir-uses-fallback"),
        demo,
        data_dir,
        authority_dir: None,
        allowed_origins: Vec::new(),
        allow_local_webhooks: false,
    };
    let (addr, router, listener) = bind_and_prepare(config).await?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(RunningServer { addr, task })
}

struct RawHttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body_bytes: Vec<u8>,
}

impl RawHttpResponse {
    fn json(&self) -> Result<Value, Box<dyn std::error::Error>> {
        let text = String::from_utf8(self.body_bytes.clone())?;
        Ok(serde_json::from_str(&text)?)
    }
}

async fn http_request_with_cookie(
    addr: SocketAddr,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    json_body: Option<&Value>,
) -> Result<RawHttpResponse, Box<dyn std::error::Error>> {
    let mut stream = TcpStream::connect(addr).await?;
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v)?,
        None => Vec::new(),
    };
    let mut raw_req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if let Some(c) = cookie {
        raw_req.push_str(&format!("Cookie: {c}\r\n"));
    }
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

    let sep = raw_resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed HTTP response: missing header separator")?;
    let head = String::from_utf8(raw_resp[..sep].to_vec())?;
    let body = raw_resp[sep + 4..].to_vec();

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

    Ok(RawHttpResponse {
        status,
        headers,
        body_bytes: body,
    })
}

fn extract_cookie_pair(resp: &RawHttpResponse) -> Result<String, Box<dyn std::error::Error>> {
    let set_cookie = resp
        .headers
        .get("set-cookie")
        .ok_or("missing Set-Cookie header")?;
    let pair = set_cookie
        .split(';')
        .next()
        .ok_or("malformed Set-Cookie header")?
        .trim()
        .to_string();
    Ok(pair)
}

async fn recv_ws_json<S>(ws: &mut S) -> Result<Value, Box<dyn std::error::Error>>
where
    S: futures_util::Stream<Item = Result<WsMessage, WsError>> + Unpin,
{
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await?
        .ok_or("WebSocket closed before expected message")??;
    let text = msg.into_text()?;
    Ok(serde_json::from_str(text.as_str())?)
}

#[tokio::test]
async fn e2e_9_non_demo_setup_auth_persistence_restart_and_logout_revocation(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDataDir::new("non-demo-persist")?;
    let server1 = spawn_server_with_config(false, Some(dir.path().to_path_buf())).await?;

    // 1. First boot uninitialized; protected APIs MUST return 401; demo-switch MUST return 403.
    let status_resp =
        http_request_with_cookie(server1.addr, "GET", "/api/auth/status", None, None).await?;
    assert_eq!(status_resp.status, 200);
    let status_json = status_resp.json()?;
    assert_eq!(status_json["initialized"], false);
    assert_eq!(status_json["demo"], false);
    assert_eq!(status_json["authenticated"], false);
    assert_eq!(status_json["demo_users"], json!([]));

    let unauth_summary =
        http_request_with_cookie(server1.addr, "GET", "/api/workspace/summary", None, None).await?;
    assert_eq!(unauth_summary.status, 401);

    let demo_switch_blocked = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "alice@example.com" })),
    )
    .await?;
    assert_eq!(demo_switch_blocked.status, 403);

    // 2. First-run setup creates Organization + Owner and issues HttpOnly session cookie.
    let setup_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/auth/setup",
        None,
        Some(&json!({
            "organization_name": "Example Workspace Corp",
            "email": "owner@example.com",
            "display_name": "Olivia Owner",
            "password": "correct-horse-battery-2026"
        })),
    )
    .await?;
    assert_eq!(setup_resp.status, 201);
    let setup_cookie_hdr = setup_resp
        .headers
        .get("set-cookie")
        .ok_or("missing Set-Cookie on setup")?;
    assert!(setup_cookie_hdr.contains("workdeck_session="));
    assert!(setup_cookie_hdr.contains("HttpOnly"));
    assert!(setup_cookie_hdr.contains("SameSite=Lax"));
    assert!(setup_cookie_hdr.contains("Max-Age=604800"));

    // Second setup attempt MUST fail with 409 Conflict.
    let dup_setup = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/auth/setup",
        None,
        Some(&json!({
            "organization_name": "Rogue Org",
            "email": "rogue@example.com",
            "display_name": "Rogue",
            "password": "rogue-password-2026"
        })),
    )
    .await?;
    assert_eq!(dup_setup.status, 409);

    // 3. Login rejects wrong password (401) and accepts real PBKDF2 password (200).
    let bad_login = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "owner@example.com",
            "password": "wrong-password-2026"
        })),
    )
    .await?;
    assert_eq!(bad_login.status, 401);

    let login_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "owner@example.com",
            "password": "correct-horse-battery-2026"
        })),
    )
    .await?;
    assert_eq!(login_resp.status, 200);
    let owner_cookie = extract_cookie_pair(&login_resp)?;
    let owner_id = login_resp.json()?["user"]["id"]
        .as_str()
        .ok_or("missing owner user.id")?
        .to_string();

    // 4. Create full office state: department, invite -> register member, channel, message, doc,
    //    task, approval, calendar meeting, and verified backup export.
    let dept_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/org/departments",
        Some(&owner_cookie),
        Some(&json!({ "name": "Platform Security" })),
    )
    .await?;
    assert_eq!(dept_resp.status, 201);
    let dept_id = dept_resp.json()?["department"]["id"]
        .as_str()
        .ok_or("missing department id")?
        .to_string();

    let inv_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/org/invites",
        Some(&owner_cookie),
        Some(&json!({
            "role": "member",
            "department_id": dept_id,
            "ttl_hours": 48,
            "max_uses": 2
        })),
    )
    .await?;
    assert_eq!(inv_resp.status, 201);
    let invite_code = inv_resp.json()?["invite"]["code"]
        .as_str()
        .ok_or("missing invite code")?
        .to_string();

    let reg_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/auth/register",
        None,
        Some(&json!({
            "invite_code": invite_code,
            "email": "member@example.com",
            "display_name": "Mia Member",
            "title": "Systems Engineer",
            "password": "member-secure-password-2026"
        })),
    )
    .await?;
    assert_eq!(reg_resp.status, 201);
    let member_id = reg_resp.json()?["user"]["id"]
        .as_str()
        .ok_or("missing member id")?
        .to_string();

    let ch_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/channels",
        Some(&owner_cookie),
        Some(&json!({
            "name": "platform-launch",
            "topic": "Clean-room v1 launch checklist"
        })),
    )
    .await?;
    assert_eq!(ch_resp.status, 201);

    let msg_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/messages",
        Some(&owner_cookie),
        Some(&json!({
            "channel": "#platform-launch",
            "body": "Persisted launch announcement @member"
        })),
    )
    .await?;
    assert_eq!(msg_resp.status, 201);

    let doc_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/docs/import-markdown",
        Some(&owner_cookie),
        Some(&json!({
            "id": "doc-launch-plan",
            "markdown": "# Launch Plan\n\nAll services self-hosted and audited."
        })),
    )
    .await?;
    assert_eq!(doc_resp.status, 201);

    let task_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/tasks",
        Some(&owner_cookie),
        Some(&json!({
            "title": "Verify backup restore drill",
            "priority": "high",
            "assignee_id": member_id
        })),
    )
    .await?;
    assert_eq!(task_resp.status, 201);

    let approval_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/approvals",
        Some(&owner_cookie),
        Some(&json!({
            "template_id": "tpl-procurement",
            "category": "procurement",
            "title": "Conference Room Display Stand",
            "fields": { "item_name": "Mobile Stand", "quantity": "2" },
            "stages": [{ "label": "Owner Signoff", "approver_id": owner_id }]
        })),
    )
    .await?;
    assert_eq!(approval_resp.status, 201);

    let start = Utc::now() + ChronoDuration::hours(4);
    let end = start + ChronoDuration::hours(1);
    let mtg_resp = http_request_with_cookie(
        server1.addr,
        "POST",
        "/api/calendar/events",
        Some(&owner_cookie),
        Some(&json!({
            "title": "Launch Readiness Review",
            "start_at": start,
            "end_at": end,
            "attendee_ids": [member_id]
        })),
    )
    .await?;
    assert_eq!(mtg_resp.status, 201);

    let export_resp = http_request_with_cookie(
        server1.addr,
        "GET",
        "/api/admin/export",
        Some(&owner_cookie),
        None,
    )
    .await?;
    assert_eq!(export_resp.status, 200);
    let bundle: VerifiedBackupBundle = serde_json::from_value(export_resp.json()?)?;
    assert!(bundle.verify_integrity());

    // 5. Restart server on the SAME data_dir!
    drop(server1);
    let server2 = spawn_server_with_config(false, Some(dir.path().to_path_buf())).await?;

    // Unauthenticated still blocked with 401.
    let unauth_after =
        http_request_with_cookie(server2.addr, "GET", "/api/channels", None, None).await?;
    assert_eq!(unauth_after.status, 401);

    // Pre-restart session cookie STILL authenticates because session.key persisted!
    let summary_after = http_request_with_cookie(
        server2.addr,
        "GET",
        "/api/workspace/summary",
        Some(&owner_cookie),
        None,
    )
    .await?;
    assert_eq!(summary_after.status, 200);
    let s = summary_after.json()?;
    assert_eq!(s["organization_name"], "Example Workspace Corp");
    assert_eq!(s["initialized"], true);
    assert_eq!(s["user_count"], 2);
    assert!(s["channel_count"].as_u64().unwrap_or(0) >= 1);
    assert!(s["document_count"].as_u64().unwrap_or(0) >= 1);
    assert!(s["task_count"].as_u64().unwrap_or(0) >= 1);
    assert!(s["pending_approval_count"].as_u64().unwrap_or(0) >= 1);
    assert!(s["calendar_event_count"].as_u64().unwrap_or(0) >= 1);

    // 6. Logout revokes session, clears cookie, and sets Clear-Site-Data header.
    let logout_resp = http_request_with_cookie(
        server2.addr,
        "POST",
        "/api/auth/logout",
        Some(&owner_cookie),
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

    // Replaying revoked cookie MUST return 401 Unauthorized.
    let replay_resp = http_request_with_cookie(
        server2.addr,
        "GET",
        "/api/workspace/summary",
        Some(&owner_cookie),
        None,
    )
    .await?;
    assert_eq!(replay_resp.status, 401);
    Ok(())
}

#[tokio::test]
async fn e2e_10_safe_attachment_upload_and_download_blocks_inline_html(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDataDir::new("blobs-e2e")?;
    let server = spawn_server_with_config(true, Some(dir.path().to_path_buf())).await?;

    // 1. Upload HTML payload — must be downgraded and forced to Content-Disposition: attachment.
    let html_payload = b"<!doctype html><html><body><script>alert('xss')</script></body></html>";
    let up_html = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/files",
        None,
        Some(&json!({
            "filename": "report.html",
            "content_type": "text/html",
            "data_b64": BASE64.encode(html_payload)
        })),
    )
    .await?;
    assert_eq!(up_html.status, 201);
    let html_meta = up_html.json()?["file"].clone();
    assert_eq!(html_meta["content_type"], "application/octet-stream");
    let html_blob_id = html_meta["blob_id"]
        .as_str()
        .ok_or("missing html blob_id")?;

    let dl_html = http_request_with_cookie(
        server.addr,
        "GET",
        &format!("/api/files/{html_blob_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(dl_html.status, 200);
    assert_eq!(dl_html.body_bytes, html_payload);
    assert_eq!(
        dl_html
            .headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );
    assert_eq!(
        dl_html.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert!(dl_html
        .headers
        .get("content-disposition")
        .is_some_and(|cd| cd.starts_with("attachment;") && cd.contains("report.html")));

    // 2. Upload legitimate PNG image — served inline safely with nosniff.
    let png_payload = b"\x89PNG\r\n\x1a\nworkdeck-png-preview";
    let up_png = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/files",
        None,
        Some(&json!({
            "filename": "architecture.png",
            "content_type": "image/png",
            "data_b64": BASE64.encode(png_payload)
        })),
    )
    .await?;
    assert_eq!(up_png.status, 201);
    let png_blob_id = up_png.json()?["file"]["blob_id"]
        .as_str()
        .ok_or("missing png blob_id")?
        .to_string();

    let dl_png = http_request_with_cookie(
        server.addr,
        "GET",
        &format!("/api/files/{png_blob_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(dl_png.status, 200);
    assert_eq!(dl_png.body_bytes, png_payload);
    assert_eq!(
        dl_png.headers.get("content-type").map(String::as_str),
        Some("image/png")
    );
    assert!(dl_png
        .headers
        .get("content-disposition")
        .is_some_and(|cd| cd.starts_with("inline;") && cd.contains("architecture.png")));
    Ok(())
}

#[tokio::test]
async fn e2e_11_multi_stage_oa_approval_and_audit_chain_verification(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    // Templates endpoint lists all 4 built-in bilingual OA templates.
    let tpls_resp =
        http_request_with_cookie(server.addr, "GET", "/api/approvals/templates", None, None)
            .await?;
    assert_eq!(tpls_resp.status, 200);
    assert_eq!(
        tpls_resp.json()?["templates"].as_array().map(Vec::len),
        Some(4)
    );

    // Demo-switch to Bob (Member), Alice (Admin), and Carol (Operator).
    let bob_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "bob@example.com" })),
    )
    .await?;
    assert_eq!(bob_switch.status, 200);
    let bob_cookie = extract_cookie_pair(&bob_switch)?;

    let alice_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "alice@example.com" })),
    )
    .await?;
    assert_eq!(alice_switch.status, 200);
    let alice_cookie = extract_cookie_pair(&alice_switch)?;

    let carol_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "carol@example.com" })),
    )
    .await?;
    assert_eq!(carol_switch.status, 200);
    let carol_cookie = extract_cookie_pair(&carol_switch)?;

    // Bob submits a 2-stage OA procurement approval: Stage 1 = Alice, Stage 2 = Carol.
    let submit_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/approvals",
        Some(&bob_cookie),
        Some(&json!({
            "template_id": "tpl-procurement",
            "category": "procurement",
            "title": "4K USB-C Conference Camera",
            "fields": { "item_name": "4K Camera", "quantity": "3" },
            "stages": [
                { "label": "Engineering VP Approval", "approver_id": "user-alice" },
                { "label": "IT Ops Provisioning Signoff", "approver_id": "user-carol" }
            ]
        })),
    )
    .await?;
    assert_eq!(submit_resp.status, 201);
    let approval_id = submit_resp.json()?["approval"]["id"]
        .as_str()
        .ok_or("missing approval id")?
        .to_string();

    // Carol cannot skip ahead and approve Stage 1 out of order (403).
    let wrong_stage = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/approvals/{approval_id}/decide"),
        Some(&carol_cookie),
        Some(&json!({ "approved": true })),
    )
    .await?;
    assert_eq!(wrong_stage.status, 403);

    // Stage 1: Alice approves -> overall status remains Pending, current_stage advances to 1.
    let stage1_resp = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/approvals/{approval_id}/decide"),
        Some(&alice_cookie),
        Some(&json!({ "approved": true, "comment": "Approved for Q2 budget" })),
    )
    .await?;
    assert_eq!(stage1_resp.status, 200);
    let s1 = stage1_resp.json()?["approval"].clone();
    assert_eq!(s1["status"], "pending");
    assert_eq!(s1["current_stage"], 1);
    assert_eq!(s1["stages"][0]["status"], "approved");
    assert_eq!(s1["stages"][1]["status"], "pending");

    // Stage 2: Carol approves -> overall status transitions to Approved!
    let stage2_resp = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/approvals/{approval_id}/decide"),
        Some(&carol_cookie),
        Some(&json!({ "approved": true, "comment": "Hardware compatibility confirmed" })),
    )
    .await?;
    assert_eq!(stage2_resp.status, 200);
    let s2 = stage2_resp.json()?["approval"].clone();
    assert_eq!(s2["status"], "approved");
    assert_eq!(s2["stages"][1]["status"], "approved");

    // SHA-256 Cordon audit chain remains intact and recorded both OA stage decisions.
    let audit_resp =
        http_request_with_cookie(server.addr, "GET", "/api/audit", Some(&alice_cookie), None)
            .await?;
    assert_eq!(audit_resp.status, 200);
    let audit_json = audit_resp.json()?;
    assert_eq!(audit_json["valid"], true);
    let entries = audit_json["entries"]
        .as_array()
        .ok_or("audit entries not an array")?;
    assert!(
        entries
            .iter()
            .filter(|e| e["action"] == "office.approval.decide")
            .count()
            >= 2
    );
    Ok(())
}

#[tokio::test]
async fn e2e_12_calendar_room_double_booking_returns_409_conflict(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;
    let base = Utc::now() + ChronoDuration::hours(24);
    let slot1_start = base;
    let slot1_end = base + ChronoDuration::hours(1);

    let first = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/calendar/events",
        None,
        Some(&json!({
            "title": "Architecture Review",
            "description": "Zero-trust panel casting review",
            "attendee_ids": ["user-bob", "user-carol"],
            "start_at": slot1_start,
            "end_at": slot1_end,
            "room_panel_id": DEMO_PANEL_ID
        })),
    )
    .await?;
    assert_eq!(first.status, 201);
    let first_event = first.json()?["event"].clone();
    let event_id = first_event["id"]
        .as_str()
        .ok_or("missing event id")?
        .to_string();
    assert!(first_event["meeting_room_code"]
        .as_str()
        .is_some_and(|c| c.starts_with("MTG-")));

    // Overlapping booking on panel-room-301 MUST return 409 Conflict!
    let overlap = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/calendar/events",
        None,
        Some(&json!({
            "title": "Conflicting Sync",
            "start_at": base + ChronoDuration::minutes(30),
            "end_at": base + ChronoDuration::minutes(90),
            "room_panel_id": DEMO_PANEL_ID
        })),
    )
    .await?;
    assert_eq!(overlap.status, 409);
    assert_eq!(overlap.json()?["code"], "room_booking_conflict");

    // RSVP works cleanly.
    let rsvp = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/calendar/events/{event_id}/rsvp"),
        None,
        Some(&json!({ "status": "accepted" })),
    )
    .await?;
    assert_eq!(rsvp.status, 200);

    // Deleting the first booking frees the room slot.
    let del = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/calendar/events/{event_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(del.status, 200);

    let rebook = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/calendar/events",
        None,
        Some(&json!({
            "title": "Rebooked Sync",
            "start_at": base + ChronoDuration::minutes(30),
            "end_at": base + ChronoDuration::minutes(90),
            "room_panel_id": DEMO_PANEL_ID
        })),
    )
    .await?;
    assert_eq!(rebook.status, 201);
    Ok(())
}

#[tokio::test]
async fn e2e_13_global_bilingual_english_and_cjk_search() -> Result<(), Box<dyn std::error::Error>>
{
    let server = spawn_test_server().await?;

    // Seed Chinese document + message and English task.
    let doc_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/docs/import-markdown",
        None,
        Some(&json!({
            "id": "doc-wireless-cast-zh",
            "markdown": "# 无线投屏操作指南\n\n支持 Android 会议室大屏低延迟无线投屏。"
        })),
    )
    .await?;
    assert_eq!(doc_resp.status, 201);

    let msg_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/messages",
        None,
        Some(&json!({
            "channel": "#general",
            "body": "三楼会议室无线投屏联调测试已通过"
        })),
    )
    .await?;
    assert_eq!(msg_resp.status, 201);

    let task_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/tasks",
        None,
        Some(&json!({
            "title": "Calibrate Ultrasonic Telemetry Probe",
            "description": "Verify firmware metrics for conference room panels"
        })),
    )
    .await?;
    assert_eq!(task_resp.status, 201);

    // Search Chinese CJK query ("无线投屏" percent-encoded UTF-8).
    let zh_resp = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/search?q=%E6%97%A0%E7%BA%BF%E6%8A%95%E5%B1%8F&limit=10",
        None,
        None,
    )
    .await?;
    assert_eq!(zh_resp.status, 200);
    let zh_json = zh_resp.json()?;
    let zh_hits = zh_json["hits"].as_array().ok_or("zh hits not an array")?;
    assert!(zh_hits.len() >= 2);
    assert_eq!(zh_hits[0]["id"], "doc-wireless-cast-zh");
    assert!(zh_hits.iter().any(|h| h["kind"] == "message"));

    // Search English query.
    let en_resp = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/search?q=Ultrasonic%20Telemetry&limit=10",
        None,
        None,
    )
    .await?;
    assert_eq!(en_resp.status, 200);
    let en_json = en_resp.json()?;
    let en_hits = en_json["hits"].as_array().ok_or("en hits not an array")?;
    assert!(en_hits.iter().any(|h| h["kind"] == "task"));
    Ok(())
}

#[tokio::test]
async fn e2e_14_copilot_and_external_mcp_gateway_enforce_cordon_tiers(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    // 1. Copilot L1 allowed: /task creates a Kanban task immediately with audit metadata.
    let task_chat = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/copilot/chat",
        None,
        Some(&json!({ "prompt": "/task Audit conference room Wi-Fi --priority high" })),
    )
    .await?;
    assert_eq!(task_chat.status, 200);
    let task_reply = task_chat.json()?;
    assert_eq!(task_reply["status"], "completed");
    assert_eq!(task_reply["action_invoked"], "office.task.create");
    assert!(task_reply["audit_seq"].as_u64().is_some());

    // 2. Copilot L2 requires Ed25519 human consent: /restart panel-room-301 returns consent card.
    let restart_chat = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/copilot/chat",
        None,
        Some(&json!({ "prompt": format!("/restart {DEMO_PANEL_ID}") })),
    )
    .await?;
    assert_eq!(restart_chat.status, 200);
    let restart_reply = restart_chat.json()?;
    assert_eq!(restart_reply["status"], "consent_required");
    assert_eq!(restart_reply["action_invoked"], "panel.app.restart");
    assert!(restart_reply["pending_consent"]["requestId"]
        .as_str()
        .is_some());
    assert_eq!(restart_reply["card"]["payload"]["kind"], "approval_request");

    // 3. External MCP JSON-RPC 2.0: initialize, ping, tools/list (hiding L3), tools/call!
    let mcp_init = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mcp",
        None,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        })),
    )
    .await?;
    assert_eq!(mcp_init.status, 200);
    let init_json = mcp_init.json()?;
    assert_eq!(init_json["result"]["serverInfo"]["name"], "workdeck-mcp");
    assert_eq!(init_json["result"]["protocolVersion"], "2025-03-26");

    let mcp_ping = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mcp",
        None,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "ping",
            "params": {}
        })),
    )
    .await?;
    assert_eq!(mcp_ping.status, 200);
    assert_eq!(mcp_ping.json()?["result"], json!({}));

    let mcp_list = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mcp",
        None,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/list",
            "params": {}
        })),
    )
    .await?;
    assert_eq!(mcp_list.status, 200);
    let tools = mcp_list.json()?["result"]["tools"]
        .as_array()
        .ok_or("MCP tools not an array")?
        .clone();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"office.workspace.summary"));
    assert!(names.contains(&"panel.health.inspect"));
    assert!(names.contains(&"infra.domain.audit_dns"));
    assert!(
        !names.contains(&"panel.factory.reset"),
        "L3Forbidden tool MUST be hidden from MCP tools/list"
    );
    assert!(
        !names.contains(&"infra.domain.delete_zone"),
        "L3Forbidden infra tool MUST be hidden from MCP tools/list"
    );

    // tools/call on L0 office.workspace.summary succeeds with structuredContent + auditSeq.
    let mcp_call = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mcp",
        None,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "office.workspace.summary",
                "arguments": {}
            }
        })),
    )
    .await?;
    assert_eq!(mcp_call.status, 200);
    let call_res = mcp_call.json()?["result"].clone();
    assert_eq!(call_res["isError"], false);
    assert_eq!(
        call_res["structuredContent"]["organization_name"],
        "Workdeck Demo Workspace"
    );
    assert!(call_res["_meta"]["auditSeq"].as_u64().is_some());

    // Direct MCP tools/call on L3 panel.factory.reset is denied (-32003); L2 restart requires consent (-32001).
    let mcp_l3 = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mcp",
        None,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "panel.factory.reset",
                "arguments": { "panel_id": DEMO_PANEL_ID }
            }
        })),
    )
    .await?;
    assert_eq!(
        mcp_l3.json()?["error"]["code"],
        PERMISSION_DENIED_ERROR_CODE
    );

    let mcp_l2 = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mcp",
        None,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "panel.app.restart",
                "arguments": { "panel_id": DEMO_PANEL_ID }
            }
        })),
    )
    .await?;
    assert_eq!(mcp_l2.json()?["error"]["code"], CONSENT_REQUIRED_ERROR_CODE);

    // Unified audit chain stays valid across HTTP Copilot and MCP gateway calls.
    let verify =
        http_request_with_cookie(server.addr, "GET", "/api/audit/verify", None, None).await?;
    assert_eq!(verify.json()?["valid"], true);
    Ok(())
}

#[tokio::test]
async fn e2e_15_realtime_workspace_ws_live_broadcast_and_cswsh_rejection(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;
    let ws_url = format!("ws://{}/ws/workspace", server.addr);

    // 1. Cross-origin attacker MUST be rejected with 403 Forbidden (CSWSH defense).
    let mut evil_req = ws_url.as_str().into_client_request()?;
    evil_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_static("https://attacker.example.com"),
    );
    match tokio_tungstenite::connect_async(evil_req).await {
        Err(WsError::Http(resp)) => assert_eq!(resp.status().as_u16(), 403),
        other => return Err(format!("expected 403 for evil Origin, got: {other:?}").into()),
    }

    // 2. Same-origin loopback connects cleanly and receives live presence_update.
    let mut ok_req = ws_url.as_str().into_client_request()?;
    ok_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ok_req).await?;

    let presence = recv_ws_json(&mut ws).await?;
    assert_eq!(presence["type"], "presence_update");
    assert!(presence["online_users"]
        .as_array()
        .ok_or("online_users not an array")?
        .iter()
        .any(|u| u["user_id"] == "user-alice"));

    // 3. Ping -> Pong & Typing indicator broadcast.
    ws.send(WsMessage::Text(
        json!({ "type": "ping" }).to_string().into(),
    ))
    .await?;
    let pong = recv_ws_json(&mut ws).await?;
    assert_eq!(pong["type"], "pong");

    ws.send(WsMessage::Text(
        json!({ "type": "typing", "channel": "#general" })
            .to_string()
            .into(),
    ))
    .await?;
    let typing = recv_ws_json(&mut ws).await?;
    assert_eq!(typing["type"], "typing");
    assert_eq!(typing["channel"], "#general");

    // 4. Posting a message via REST broadcasts `message_created` live over /ws/workspace!
    let post_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/messages",
        None,
        Some(&json!({
            "channel": "#general",
            "body": "Live WebSocket broadcast check"
        })),
    )
    .await?;
    assert_eq!(post_resp.status, 201);
    let posted_id = post_resp.json()?["message"]["id"]
        .as_str()
        .ok_or("missing posted message id")?
        .to_string();

    let live_evt = recv_ws_json(&mut ws).await?;
    assert_eq!(live_evt["type"], "message_created");
    assert_eq!(live_evt["message"]["id"], posted_id);
    assert_eq!(
        live_evt["message"]["body"],
        "Live WebSocket broadcast check"
    );
    Ok(())
}

#[tokio::test]
async fn e2e_16_two_peer_webrtc_meeting_signaling_relay() -> Result<(), Box<dyn std::error::Error>>
{
    let server = spawn_test_server().await?;
    let meeting_url = format!("ws://{}/ws/meeting/mtg-demo-1", server.addr);

    // CSWSH protection on /ws/meeting/{meeting_id}.
    let mut evil_req = meeting_url.as_str().into_client_request()?;
    evil_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_static("https://evil.example.com"),
    );
    match tokio_tungstenite::connect_async(evil_req).await {
        Err(WsError::Http(resp)) => assert_eq!(resp.status().as_u16(), 403),
        other => return Err(format!("expected 403 for evil Origin, got: {other:?}").into()),
    }

    let origin_header = format!("http://{}", server.addr);

    // Switch to Bob to obtain a second distinct user cookie for Peer B.
    let bob_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "bob@example.com" })),
    )
    .await?;
    let bob_cookie = extract_cookie_pair(&bob_switch)?;

    // Peer A (Alice) connects & joins.
    let mut req_a = meeting_url.as_str().into_client_request()?;
    req_a
        .headers_mut()
        .insert("Origin", HeaderValue::from_str(&origin_header)?);
    let (mut ws_a, _) = tokio_tungstenite::connect_async(req_a).await?;

    ws_a.send(WsMessage::Text(
        json!({
            "type": "join",
            "display_name": "Alice Chen",
            "audio_enabled": true,
            "video_enabled": true
        })
        .to_string()
        .into(),
    ))
    .await?;
    let joined_a = recv_ws_json(&mut ws_a).await?;
    assert_eq!(joined_a["type"], "room_joined");
    assert_eq!(joined_a["meeting_id"], "mtg-demo-1");
    let peer_a = joined_a["peer_id"]
        .as_str()
        .ok_or("missing peer_a id")?
        .to_string();

    // Peer B (Bob) connects & joins.
    let mut req_b = meeting_url.as_str().into_client_request()?;
    req_b
        .headers_mut()
        .insert("Origin", HeaderValue::from_str(&origin_header)?);
    req_b
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&bob_cookie)?);
    let (mut ws_b, _) = tokio_tungstenite::connect_async(req_b).await?;

    ws_b.send(WsMessage::Text(
        json!({
            "type": "join",
            "display_name": "Bob Lin",
            "audio_enabled": true,
            "video_enabled": false
        })
        .to_string()
        .into(),
    ))
    .await?;
    let joined_b = recv_ws_json(&mut ws_b).await?;
    assert_eq!(joined_b["type"], "room_joined");
    assert_eq!(joined_b["participants"].as_array().map(Vec::len), Some(2));
    let peer_b = joined_b["peer_id"]
        .as_str()
        .ok_or("missing peer_b id")?
        .to_string();

    // Peer A receives `peer_joined` for Peer B.
    let peer_joined = recv_ws_json(&mut ws_a).await?;
    assert_eq!(peer_joined["type"], "peer_joined");
    assert_eq!(peer_joined["participant"]["peer_id"], peer_b);
    assert_eq!(peer_joined["participant"]["display_name"], "Bob Lin");

    // Oversized SDP (> 64 KiB) is cleanly rejected with `sdp_too_large`.
    let huge_sdp = "a".repeat(MAX_SDP_BYTES + 1);
    ws_a.send(WsMessage::Text(
        json!({
            "type": "offer",
            "target_peer_id": peer_b,
            "sdp": huge_sdp
        })
        .to_string()
        .into(),
    ))
    .await?;
    let sdp_err = recv_ws_json(&mut ws_a).await?;
    assert_eq!(sdp_err["type"], "error");
    assert_eq!(sdp_err["code"], "sdp_too_large");

    // Offer A -> B
    let offer_sdp = "v=0\r\no=- 1001 2 IN IP4 192.0.2.10\r\ns=WorkdeckCall\r\n";
    ws_a.send(WsMessage::Text(
        json!({
            "type": "offer",
            "target_peer_id": peer_b,
            "sdp": offer_sdp
        })
        .to_string()
        .into(),
    ))
    .await?;
    let got_offer = recv_ws_json(&mut ws_b).await?;
    assert_eq!(got_offer["type"], "offer");
    assert_eq!(got_offer["from_peer_id"], peer_a);
    assert_eq!(got_offer["sdp"], offer_sdp);

    // Answer B -> A
    let answer_sdp = "v=0\r\no=- 2002 2 IN IP4 198.51.100.20\r\ns=WorkdeckCall\r\n";
    ws_b.send(WsMessage::Text(
        json!({
            "type": "answer",
            "target_peer_id": peer_a,
            "sdp": answer_sdp
        })
        .to_string()
        .into(),
    ))
    .await?;
    let got_answer = recv_ws_json(&mut ws_a).await?;
    assert_eq!(got_answer["type"], "answer");
    assert_eq!(got_answer["from_peer_id"], peer_b);
    assert_eq!(got_answer["sdp"], answer_sdp);

    // ICE candidate A -> B
    let ice_candidate = "candidate:1 1 UDP 2122252543 192.0.2.10 54400 typ host";
    ws_a.send(WsMessage::Text(
        json!({
            "type": "ice_candidate",
            "target_peer_id": peer_b,
            "candidate": ice_candidate,
            "sdp_mid": "0",
            "sdp_mline_index": 0
        })
        .to_string()
        .into(),
    ))
    .await?;
    let got_ice = recv_ws_json(&mut ws_b).await?;
    assert_eq!(got_ice["type"], "ice_candidate");
    assert_eq!(got_ice["from_peer_id"], peer_a);
    assert_eq!(got_ice["candidate"], ice_candidate);
    assert_eq!(got_ice["sdp_mid"], "0");
    assert_eq!(got_ice["sdp_mline_index"], 0);

    // Peer B disconnects -> Peer A immediately receives `peer_left`.
    ws_b.close(None).await?;
    drop(ws_b);
    let left_evt = recv_ws_json(&mut ws_a).await?;
    assert_eq!(left_evt["type"], "peer_left");
    assert_eq!(left_evt["peer_id"], peer_b);
    Ok(())
}

async fn http_request_with_headers(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    json_body: Option<&Value>,
) -> Result<RawHttpResponse, Box<dyn std::error::Error>> {
    let mut stream = TcpStream::connect(addr).await?;
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v)?,
        None => Vec::new(),
    };
    let mut raw_req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    for (k, v) in extra_headers {
        raw_req.push_str(&format!("{k}: {v}\r\n"));
    }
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

    let sep = raw_resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed HTTP response: missing header separator")?;
    let head = String::from_utf8(raw_resp[..sep].to_vec())?;
    let body = raw_resp[sep + 4..].to_vec();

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

    Ok(RawHttpResponse {
        status,
        headers,
        body_bytes: body,
    })
}

async fn spawn_server_with_web_dir(
    web_dir: PathBuf,
    demo: bool,
    data_dir: Option<PathBuf>,
) -> Result<RunningServer, Box<dyn std::error::Error>> {
    let config = ServerConfig {
        bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        web_dir,
        demo,
        data_dir,
        authority_dir: None,
        allowed_origins: Vec::new(),
        allow_local_webhooks: false,
    };
    let (addr, router, listener) = bind_and_prepare(config).await?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(RunningServer { addr, task })
}

#[tokio::test]
async fn e2e_17_embedded_web_assets_etag_304_and_disk_override(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Nonexistent web_dir falls back cleanly to compiled-in single-binary embedded assets.
    let server = spawn_test_server().await?;

    let index = http_request_with_headers(server.addr, "GET", "/", &[], None).await?;
    assert_eq!(index.status, 200);
    assert_eq!(
        index.headers.get("cache-control").map(String::as_str),
        Some("no-store")
    );
    let index_html = String::from_utf8(index.body_bytes)?;
    assert!(index_html.contains("Workdeck"));
    assert!(!index_html.contains("{{CSP_NONCE}}"));

    let assets = [
        ("/styles.css", "text/css; charset=utf-8"),
        ("/app.js", "application/javascript; charset=utf-8"),
        ("/personal.js", "application/javascript; charset=utf-8"),
        ("/personal.css", "text/css; charset=utf-8"),
        (
            "/manifest.webmanifest",
            "application/manifest+json; charset=utf-8",
        ),
        ("/icon.svg", "image/svg+xml; charset=utf-8"),
        ("/favicon.ico", "image/svg+xml; charset=utf-8"),
    ];

    for (path, expected_ct) in assets {
        let resp = http_request_with_headers(server.addr, "GET", path, &[], None).await?;
        assert_eq!(resp.status, 200, "expected 200 for {path}");
        assert_eq!(
            resp.headers.get("content-type").map(String::as_str),
            Some(expected_ct),
            "wrong content-type for {path}"
        );
        assert_eq!(
            resp.headers.get("cache-control").map(String::as_str),
            Some("public, max-age=300")
        );
        assert!(!resp.body_bytes.is_empty(), "empty body for {path}");

        let etag = resp
            .headers
            .get("etag")
            .ok_or_else(|| format!("missing ETag header for {path}"))?
            .clone();
        assert!(etag.starts_with('"') && etag.ends_with('"'));

        // Exact If-None-Match returns 304 Not Modified with empty body.
        let not_mod = http_request_with_headers(
            server.addr,
            "GET",
            path,
            &[("If-None-Match", etag.as_str())],
            None,
        )
        .await?;
        assert_eq!(not_mod.status, 304, "expected 304 for {path}");
        assert!(not_mod.body_bytes.is_empty());
        assert_eq!(not_mod.headers.get("etag"), Some(&etag));

        // Weak ETag variant also matches per RFC 9110.
        let weak = format!("W/{etag}");
        let weak_304 = http_request_with_headers(
            server.addr,
            "GET",
            path,
            &[("If-None-Match", weak.as_str())],
            None,
        )
        .await?;
        assert_eq!(weak_304.status, 304, "expected weak 304 for {path}");
    }

    // 2. When web_dir exists on disk, disk assets override embedded assets cleanly.
    let tmp_web = std::env::temp_dir().join(format!("workdeck-e2e-web-{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&tmp_web).await?;
    tokio::fs::write(
        tmp_web.join("index.html"),
        "<!doctype html><html><body>Disk Override<script nonce=\"{{CSP_NONCE}}\"></script></body></html>",
    )
    .await?;
    tokio::fs::write(
        tmp_web.join("icon.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- disk-icon --></svg>",
    )
    .await?;

    let disk_server = spawn_server_with_web_dir(tmp_web.clone(), true, None).await?;
    let disk_index = http_request_with_headers(disk_server.addr, "GET", "/", &[], None).await?;
    assert_eq!(disk_index.status, 200);
    let disk_html = String::from_utf8(disk_index.body_bytes)?;
    assert!(disk_html.contains("Disk Override"));
    assert!(!disk_html.contains("{{CSP_NONCE}}"));

    let disk_icon =
        http_request_with_headers(disk_server.addr, "GET", "/icon.svg", &[], None).await?;
    assert_eq!(disk_icon.status, 200);
    assert!(String::from_utf8(disk_icon.body_bytes)?.contains("disk-icon"));

    let disk_ver =
        http_request_with_headers(disk_server.addr, "GET", "/api/version", &[], None).await?;
    assert_eq!(disk_ver.status, 200);
    assert_eq!(disk_ver.json()?["web_asset_source"], "disk");

    let _ = tokio::fs::remove_dir_all(&tmp_web).await;
    Ok(())
}

#[tokio::test]
async fn e2e_18_version_diagnostics_endpoint() -> Result<(), Box<dyn std::error::Error>> {
    // Public (no auth required) even in non-demo production mode.
    let tmp_data = std::env::temp_dir().join(format!("workdeck-e2e-ver-{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&tmp_data).await?;

    let prod_server = spawn_server_with_web_dir(
        PathBuf::from("nonexistent-web-dir-uses-embedded"),
        false,
        Some(tmp_data.clone()),
    )
    .await?;

    let resp =
        http_request_with_headers(prod_server.addr, "GET", "/api/version", &[], None).await?;
    assert_eq!(resp.status, 200);
    let body = resp.json()?;
    assert_eq!(body["name"], "workdeck-server");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["wire_protocol_version"], WIRE_PROTOCOL_VERSION);
    assert_eq!(body["demo"], false);
    assert_eq!(body["persistent"], true);
    assert_eq!(body["web_asset_source"], "embedded");
    assert!(body["uptime_secs"].as_u64().is_some());

    // Demo in-memory server reports demo=true, persistent=false.
    let demo_server = spawn_test_server().await?;
    let demo_resp =
        http_request_with_headers(demo_server.addr, "GET", "/api/version", &[], None).await?;
    assert_eq!(demo_resp.status, 200);
    let demo_body = demo_resp.json()?;
    assert_eq!(demo_body["demo"], true);
    assert_eq!(demo_body["persistent"], false);
    assert_eq!(demo_body["web_asset_source"], "embedded");

    let _ = tokio::fs::remove_dir_all(&tmp_data).await;
    Ok(())
}

#[tokio::test]
async fn e2e_19_auth_rate_limiter_returns_429_with_retry_after(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;
    let payload = json!({
        "email": "nonexistent-rate-limit@example.com",
        "password": "wrong-password"
    });

    // First 25 failed login attempts from TEST-NET-3 IP return 401 Unauthorized.
    for attempt in 0..25 {
        let resp = http_request_with_headers(
            server.addr,
            "POST",
            "/api/auth/login",
            &[("X-Forwarded-For", "203.0.113.55")],
            Some(&payload),
        )
        .await?;
        assert_eq!(
            resp.status,
            401,
            "expected 401 before limit on attempt {}",
            attempt + 1
        );
    }

    // 26th attempt from the same client IP MUST return 429 Too Many Requests with Retry-After.
    let throttled = http_request_with_headers(
        server.addr,
        "POST",
        "/api/auth/login",
        &[("X-Forwarded-For", "203.0.113.55")],
        Some(&payload),
    )
    .await?;
    assert_eq!(throttled.status, 429);
    let retry_after: u64 = throttled
        .headers
        .get("retry-after")
        .ok_or("missing Retry-After header on 429")?
        .parse()?;
    assert!(retry_after >= 1);

    let err_json = throttled.json()?;
    assert_eq!(err_json["error"], "rate_limited");
    assert_eq!(
        err_json["message"],
        "Too many authentication attempts. Please retry later."
    );
    assert!(err_json["retry_after_secs"].as_u64().unwrap_or(0) >= 1);

    // Distinct client IP (TEST-NET-2) is isolated and still receives 401 rather than 429.
    let other_client = http_request_with_headers(
        server.addr,
        "POST",
        "/api/auth/login",
        &[("X-Forwarded-For", "198.51.100.99")],
        Some(&payload),
    )
    .await?;
    assert_eq!(other_client.status, 401);
    Ok(())
}

#[tokio::test]
async fn e2e_20_patch_channel_and_calendar_event_with_conflict_and_ws_broadcast(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    // Connect to /ws/workspace to verify live channel_updated and calendar_updated broadcasts.
    let ws_url = format!("ws://{}/ws/workspace", server.addr);
    let mut ws_req = ws_url.as_str().into_client_request()?;
    ws_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await?;
    let initial_presence = recv_ws_json(&mut ws).await?;
    assert_eq!(initial_presence["type"], "presence_update");

    // 1. Create a public channel as Bob, then test Carol (forbidden) vs Bob (allowed).
    let bob_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "bob@example.com" })),
    )
    .await?;
    let bob_cookie = extract_cookie_pair(&bob_switch)?;

    let carol_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "carol@example.com" })),
    )
    .await?;
    let carol_cookie = extract_cookie_pair(&carol_switch)?;

    let created_ch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/channels",
        Some(&bob_cookie),
        Some(&json!({
            "name": "launch-v03",
            "topic": "Initial launch coordination",
            "kind": "public"
        })),
    )
    .await?;
    assert_eq!(created_ch.status, 201);
    let ch_id = created_ch.json()?["channel"]["id"]
        .as_str()
        .ok_or("missing channel id")?
        .to_string();
    let ws_created = recv_ws_json(&mut ws).await?;
    assert_eq!(ws_created["type"], "channel_created");

    // Carol (Member, non-creator) cannot PATCH Bob's channel.
    let carol_patch = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/channels/{ch_id}"),
        Some(&carol_cookie),
        Some(&json!({ "topic": "Unauthorized edit" })),
    )
    .await?;
    assert_eq!(carol_patch.status, 403);

    // Bob (creator) updates name & topic -> 200 OK + live `channel_updated` broadcast.
    let bob_patch = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/channels/{ch_id}"),
        Some(&bob_cookie),
        Some(&json!({
            "name": "launch-v03-live",
            "topic": "Production rollout checklist"
        })),
    )
    .await?;
    assert_eq!(bob_patch.status, 200);
    let updated_ch = bob_patch.json()?["channel"].clone();
    assert_eq!(updated_ch["name"], "#launch-v03-live");
    assert_eq!(updated_ch["topic"], "Production rollout checklist");

    let ws_ch_upd = recv_ws_json(&mut ws).await?;
    assert_eq!(ws_ch_upd["type"], "channel_updated");
    assert_eq!(ws_ch_upd["channel"]["name"], "#launch-v03-live");

    // 2. Calendar event PATCH: self-resize succeeds, overlapping another event returns 409.
    let base = Utc::now() + ChronoDuration::days(14);
    let evt_a_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/calendar/events",
        Some(&bob_cookie),
        Some(&json!({
            "title": "Backend Release Review",
            "description": "v0.3.0 checklist",
            "start_at": base.to_rfc3339(),
            "end_at": (base + ChronoDuration::hours(1)).to_rfc3339(),
            "room_panel_id": DEMO_PANEL_ID
        })),
    )
    .await?;
    assert_eq!(evt_a_resp.status, 201);
    let evt_a_id = evt_a_resp.json()?["event"]["id"]
        .as_str()
        .ok_or("missing evt_a id")?
        .to_string();
    let _ = recv_ws_json(&mut ws).await?; // calendar_updated created

    let evt_b_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/calendar/events",
        None,
        Some(&json!({
            "title": "Panel Firmware Demo",
            "description": "Android agent sync",
            "start_at": (base + ChronoDuration::hours(2)).to_rfc3339(),
            "end_at": (base + ChronoDuration::hours(3)).to_rfc3339(),
            "room_panel_id": DEMO_PANEL_ID
        })),
    )
    .await?;
    assert_eq!(evt_b_resp.status, 201);
    let _ = recv_ws_json(&mut ws).await?; // calendar_updated created

    // Resizing evt_a across its own original time slot succeeds without self-conflict.
    let resize_resp = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/calendar/events/{evt_a_id}"),
        Some(&bob_cookie),
        Some(&json!({
            "title": "Backend Release Review (Extended)",
            "start_at": (base + ChronoDuration::minutes(30)).to_rfc3339(),
            "end_at": (base + ChronoDuration::minutes(90)).to_rfc3339()
        })),
    )
    .await?;
    assert_eq!(resize_resp.status, 200);
    assert_eq!(
        resize_resp.json()?["event"]["title"],
        "Backend Release Review (Extended)"
    );

    let ws_cal_upd = recv_ws_json(&mut ws).await?;
    assert_eq!(ws_cal_upd["type"], "calendar_updated");
    assert_eq!(ws_cal_upd["action"], "updated");
    assert_eq!(ws_cal_upd["event_id"], evt_a_id);

    // Shifting evt_a so it overlaps evt_b on panel-room-301 returns 409 Conflict!
    let overlap_resp = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/calendar/events/{evt_a_id}"),
        Some(&bob_cookie),
        Some(&json!({
            "start_at": (base + ChronoDuration::minutes(150)).to_rfc3339(),
            "end_at": (base + ChronoDuration::minutes(210)).to_rfc3339()
        })),
    )
    .await?;
    assert_eq!(overlap_resp.status, 409);

    // Unbinding room_panel_id (null) allows moving into evt_b's slot cleanly.
    let unbind_resp = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/calendar/events/{evt_a_id}"),
        Some(&bob_cookie),
        Some(&json!({
            "start_at": (base + ChronoDuration::hours(2)).to_rfc3339(),
            "end_at": (base + ChronoDuration::hours(3)).to_rfc3339(),
            "room_panel_id": null
        })),
    )
    .await?;
    assert_eq!(unbind_resp.status, 200);
    assert!(unbind_resp.json()?["event"]["room_panel_id"].is_null());
    Ok(())
}

async fn http_request_raw_bytes(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body_bytes: &[u8],
) -> Result<RawHttpResponse, Box<dyn std::error::Error>> {
    let mut stream = TcpStream::connect(addr).await?;
    let mut raw_req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    for (k, v) in extra_headers {
        raw_req.push_str(&format!("{k}: {v}\r\n"));
    }
    raw_req.push_str("\r\n");

    stream.write_all(raw_req.as_bytes()).await?;
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).await?;
    }
    stream.flush().await?;

    let mut raw_resp = Vec::new();
    stream.read_to_end(&mut raw_resp).await?;

    let sep = raw_resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed HTTP response: missing header separator")?;
    let head = String::from_utf8(raw_resp[..sep].to_vec())?;
    let body = raw_resp[sep + 4..].to_vec();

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

    Ok(RawHttpResponse {
        status,
        headers,
        body_bytes: body,
    })
}

async fn spawn_server_with_webhooks(
    demo: bool,
    data_dir: Option<PathBuf>,
    allow_local_webhooks: bool,
) -> Result<RunningServer, Box<dyn std::error::Error>> {
    let config = ServerConfig {
        bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        web_dir: PathBuf::from("nonexistent-web-dir-uses-fallback"),
        demo,
        data_dir,
        authority_dir: None,
        allowed_origins: Vec::new(),
        allow_local_webhooks,
    };
    let (addr, router, listener) = bind_and_prepare(config).await?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(RunningServer { addr, task })
}

#[tokio::test]
async fn e2e_21_streaming_blob_upload_and_http_range_206() -> Result<(), Box<dyn std::error::Error>>
{
    let tmp = TempDataDir::new("stream-range")?;
    let server = spawn_server_with_config(true, Some(tmp.path().to_path_buf())).await?;

    // 1. Stream-upload a 128 KiB deterministic binary payload with percent-encoded filename.
    let payload: Vec<u8> = (0..(128 * 1024)).map(|i| (i % 251) as u8).collect();
    let expected_sha = sha256_hex(&payload);
    let upload = http_request_raw_bytes(
        server.addr,
        "POST",
        "/api/files/stream",
        &[
            ("Content-Type", "video/mp4"),
            ("X-Workdeck-Filename", "quarterly%20demo%20clip.mp4"),
        ],
        &payload,
    )
    .await?;
    assert_eq!(upload.status, 201);
    let file_meta = upload.json()?["file"].clone();
    assert_eq!(file_meta["filename"], "quarterly demo clip.mp4");
    assert_eq!(file_meta["size_bytes"], payload.len() as u64);
    assert_eq!(file_meta["sha256_hex"], expected_sha);
    let blob_id = file_meta["blob_id"]
        .as_str()
        .ok_or("missing blob_id")?
        .to_string();

    // 2. Full GET advertises Accept-Ranges: bytes and returns identical bytes.
    let full = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/files/{blob_id}"),
        &[],
        &[],
    )
    .await?;
    assert_eq!(full.status, 200);
    assert_eq!(
        full.headers.get("accept-ranges").map(String::as_str),
        Some("bytes")
    );
    assert_eq!(full.body_bytes, payload);

    // 3. Explicit Range returns 206 Partial Content with Content-Range & exact slice.
    let partial = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/files/{blob_id}"),
        &[("Range", "bytes=1024-2047")],
        &[],
    )
    .await?;
    assert_eq!(partial.status, 206);
    assert_eq!(
        partial.headers.get("accept-ranges").map(String::as_str),
        Some("bytes")
    );
    assert_eq!(
        partial.headers.get("content-range").map(String::as_str),
        Some(format!("bytes 1024-2047/{}", payload.len()).as_str())
    );
    assert_eq!(partial.body_bytes, payload[1024..=2047]);

    // 4. Suffix Range returns the final 256 bytes.
    let suffix = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/files/{blob_id}"),
        &[("Range", "bytes=-256")],
        &[],
    )
    .await?;
    assert_eq!(suffix.status, 206);
    assert_eq!(suffix.body_bytes, payload[payload.len() - 256..]);

    // 5. Unsatisfiable Range returns 416 Range Not Satisfiable with Content-Range: bytes */len.
    let oob = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/files/{blob_id}"),
        &[("Range", "bytes=9999999-")],
        &[],
    )
    .await?;
    assert_eq!(oob.status, 416);
    assert_eq!(
        oob.headers.get("content-range").map(String::as_str),
        Some(format!("bytes */{}", payload.len()).as_str())
    );

    // 6. Active HTML upload via stream MUST remain forced attachment even on 206 partial downloads.
    let html_bytes = b"<html><script>alert(1)</script></html>";
    let html_up = http_request_raw_bytes(
        server.addr,
        "POST",
        "/api/files/stream",
        &[
            ("Content-Type", "text/html"),
            ("X-Workdeck-Filename", "report.html"),
        ],
        html_bytes,
    )
    .await?;
    assert_eq!(html_up.status, 201);
    let html_id = html_up.json()?["file"]["blob_id"]
        .as_str()
        .ok_or("missing html blob_id")?
        .to_string();
    let html_range = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/files/{html_id}"),
        &[("Range", "bytes=0-15")],
        &[],
    )
    .await?;
    assert_eq!(html_range.status, 206);
    assert!(html_range
        .headers
        .get("content-disposition")
        .is_some_and(|v| v.starts_with("attachment;")));
    assert_eq!(
        html_range.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );

    // 7. Verify message cursor pagination (`?before=<id>&limit=<n>`) walks backwards cleanly.
    let ch_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/channels",
        None,
        Some(&json!({ "name": "cursor-walk", "topic": "Pagination test" })),
    )
    .await?;
    assert_eq!(ch_resp.status, 201);
    for idx in 1..=5 {
        let post_resp = http_request_with_cookie(
            server.addr,
            "POST",
            "/api/messages",
            None,
            Some(&json!({
                "channel": "#cursor-walk",
                "body": format!("Paginated msg #{idx}")
            })),
        )
        .await?;
        assert_eq!(post_resp.status, 201);
    }

    let p1 = http_request(
        server.addr,
        "GET",
        "/api/messages?channel=cursor-walk&limit=2",
        None,
    )
    .await?;
    assert_eq!(p1.status, 200);
    let p1_json: Value = serde_json::from_str(&p1.body)?;
    assert_eq!(p1_json["messages"].as_array().map(Vec::len), Some(2));
    assert_eq!(p1_json["messages"][0]["body"], "Paginated msg #4");
    assert_eq!(p1_json["messages"][1]["body"], "Paginated msg #5");
    let c1 = p1_json["next_cursor"]
        .as_str()
        .ok_or("expected next_cursor after page 1")?;

    let p2 = http_request(
        server.addr,
        "GET",
        &format!("/api/messages?channel=cursor-walk&limit=2&before={c1}"),
        None,
    )
    .await?;
    assert_eq!(p2.status, 200);
    let p2_json: Value = serde_json::from_str(&p2.body)?;
    assert_eq!(p2_json["messages"][0]["body"], "Paginated msg #2");
    assert_eq!(p2_json["messages"][1]["body"], "Paginated msg #3");
    let c2 = p2_json["next_cursor"]
        .as_str()
        .ok_or("expected next_cursor after page 2")?;

    let p3 = http_request(
        server.addr,
        "GET",
        &format!("/api/messages?channel=cursor-walk&limit=2&before={c2}"),
        None,
    )
    .await?;
    assert_eq!(p3.status, 200);
    let p3_json: Value = serde_json::from_str(&p3.body)?;
    assert_eq!(p3_json["messages"].as_array().map(Vec::len), Some(1));
    assert_eq!(p3_json["messages"][0]["body"], "Paginated msg #1");
    assert!(p3_json["next_cursor"].is_null());
    Ok(())
}

#[tokio::test]
async fn e2e_22_totp_2fa_setup_login_challenge_and_recovery_code(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    // 1. Login as Bob to obtain a real session cookie.
    let login_init = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "bob@example.com",
            "password": DEMO_USER_PASSWORD
        })),
    )
    .await?;
    assert_eq!(login_init.status, 200);
    let bob_cookie = extract_cookie_pair(&login_init)?;

    // 2. Start TOTP setup -> receives Base32 secret and otpauth:// URI.
    let setup = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/totp/setup",
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(setup.status, 200);
    let setup_json = setup.json()?;
    let secret_b32 = setup_json["secret_b32"]
        .as_str()
        .ok_or("missing secret_b32")?
        .to_string();
    let otpauth_uri = setup_json["otpauth_uri"]
        .as_str()
        .ok_or("missing otpauth_uri")?;
    assert!(otpauth_uri.starts_with("otpauth://totp/Workdeck:"));
    assert!(otpauth_uri.contains(&secret_b32));

    // 3. Invalid 6-digit code fails cleanly without consuming pending setup.
    let bad_enable = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/totp/enable",
        Some(&bob_cookie),
        Some(&json!({ "code": "000000" })),
    )
    .await?;
    assert_eq!(bad_enable.status, 400);

    // 4. Valid RFC 6238 code enables 2FA and returns 8 single-use recovery codes.
    let secret = TotpSecret::from_base32(&secret_b32)?;
    let now_secs = u64::try_from(Utc::now().timestamp())?;
    let valid_code = generate_totp_code(&secret, now_secs)?;
    let enable = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/totp/enable",
        Some(&bob_cookie),
        Some(&json!({ "code": valid_code })),
    )
    .await?;
    assert_eq!(enable.status, 200);
    let enable_json = enable.json()?;
    assert_eq!(enable_json["totp_enabled"], true);
    let recovery_codes: Vec<String> = enable_json["recovery_codes"]
        .as_array()
        .ok_or("missing recovery_codes")?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    assert_eq!(recovery_codes.len(), 8);

    // 5. Login without totp_code returns 401 totp_required challenge.
    let challenge = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "bob@example.com",
            "password": DEMO_USER_PASSWORD
        })),
    )
    .await?;
    assert_eq!(challenge.status, 401);
    let ch_json = challenge.json()?;
    assert_eq!(ch_json["error"], "totp_required");
    assert_eq!(ch_json["totp_required"], true);

    // 6. Login with valid TOTP code succeeds and issues session cookie.
    let totp_code_now = generate_totp_code(&secret, u64::try_from(Utc::now().timestamp())?)?;
    let login_totp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "bob@example.com",
            "password": DEMO_USER_PASSWORD,
            "totp_code": totp_code_now
        })),
    )
    .await?;
    assert_eq!(login_totp.status, 200);
    assert_eq!(login_totp.json()?["user"]["totp_enabled"], true);

    // 7. Login with recovery_codes[0] succeeds once, then replay is rejected with 401.
    let login_recovery = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "bob@example.com",
            "password": DEMO_USER_PASSWORD,
            "totp_code": recovery_codes[0]
        })),
    )
    .await?;
    assert_eq!(login_recovery.status, 200);

    let replay_recovery = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "bob@example.com",
            "password": DEMO_USER_PASSWORD,
            "totp_code": recovery_codes[0]
        })),
    )
    .await?;
    assert_eq!(replay_recovery.status, 401);

    // 8. Disable 2FA using recovery_codes[1], then password-only login works again.
    let disable = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/totp/disable",
        Some(&bob_cookie),
        Some(&json!({ "code": recovery_codes[1] })),
    )
    .await?;
    assert_eq!(disable.status, 200);
    assert_eq!(disable.json()?["totp_enabled"], false);

    let login_after_disable = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "bob@example.com",
            "password": DEMO_USER_PASSWORD
        })),
    )
    .await?;
    assert_eq!(login_after_disable.status, 200);
    Ok(())
}

#[tokio::test]
async fn e2e_23_feishu_dingtalk_incoming_webhook_and_signed_outgoing_delivery(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Default server (allow_local_webhooks=false) MUST reject loopback outgoing webhook URLs (SSRF).
    let strict_server = spawn_test_server().await?;
    let ssrf_block = http_request_with_cookie(
        strict_server.addr,
        "POST",
        "/api/webhooks/outgoing",
        None,
        Some(&json!({
            "name": "Blocked Loopback",
            "url": "http://127.0.0.1:9999/hook",
            "events": ["message.posted"]
        })),
    )
    .await?;
    assert_eq!(ssrf_block.status, 400);

    // 2. Start local mock outgoing webhook receiver verifying headers & raw body.
    #[derive(Clone)]
    struct CapturedWebhook {
        event: String,
        signature: String,
        body: Vec<u8>,
    }
    let captured: Arc<Mutex<Vec<CapturedWebhook>>> = Arc::new(Mutex::new(Vec::new()));
    let notify = Arc::new(Notify::new());
    let cap_clone = Arc::clone(&captured);
    let notify_clone = Arc::clone(&notify);

    let receiver_app = Router::new().route(
        "/hook",
        post(move |headers: AxumHeaderMap, body: Bytes| {
            let cap = Arc::clone(&cap_clone);
            let n = Arc::clone(&notify_clone);
            async move {
                let event = headers
                    .get("x-workdeck-event")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let signature = headers
                    .get("x-workdeck-signature-256")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                if let Ok(mut guard) = cap.lock() {
                    guard.push(CapturedWebhook {
                        event,
                        signature,
                        body: body.to_vec(),
                    });
                }
                n.notify_waiters();
                (axum::http::StatusCode::OK, "received")
            }
        }),
    );
    let rx_listener = TcpListener::bind("127.0.0.1:0").await?;
    let rx_addr = rx_listener.local_addr()?;
    let rx_task = tokio::spawn(async move {
        let _ = axum::serve(rx_listener, receiver_app).await;
    });

    // 3. Spin up Workdeck server with allow_local_webhooks=true.
    let server = spawn_server_with_webhooks(true, None, true).await?;

    // Subscribe to /ws/workspace for real-time incoming webhook broadcast verification.
    let ws_url = format!("ws://{}/ws/workspace", server.addr);
    let mut ws_req = ws_url.as_str().into_client_request()?;
    ws_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await?;
    let _ = recv_ws_json(&mut ws).await?; // initial presence_update

    // 4. Create outgoing webhook and test ping delivery.
    let out_create = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/webhooks/outgoing",
        None,
        Some(&json!({
            "name": "Local Sink",
            "url": format!("http://{rx_addr}/hook"),
            "events": ["message.posted"]
        })),
    )
    .await?;
    assert_eq!(out_create.status, 201);
    let out_json = out_create.json()?;
    let out_id = out_json["webhook"]["id"]
        .as_str()
        .ok_or("missing outgoing webhook id")?
        .to_string();
    let out_secret = out_json["signing_secret"]
        .as_str()
        .ok_or("missing outgoing signing_secret")?
        .to_string();

    let test_resp = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/webhooks/outgoing/{out_id}/test"),
        None,
        None,
    )
    .await?;
    assert_eq!(test_resp.status, 200);
    let test_delivery = test_resp.json()?["delivery"].clone();
    assert_eq!(test_delivery["ok"], true);
    assert_eq!(test_delivery["status_code"], 200);

    {
        let guard = captured.lock().map_err(|_| "lock poisoned")?;
        assert_eq!(guard.len(), 1);
        assert_eq!(guard[0].event, "webhook.test");
        assert!(verify_webhook_signature(
            &out_secret,
            &guard[0].body,
            &guard[0].signature
        ));
    }

    // 5. Create HMAC-signed incoming webhook bound to #ops-conference-rooms.
    let in_create = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/webhooks/incoming",
        None,
        Some(&json!({
            "name": "CI Alert Bot",
            "channel_id": "#ops-conference-rooms",
            "with_signing_secret": true
        })),
    )
    .await?;
    assert_eq!(in_create.status, 201);
    let in_json = in_create.json()?;
    let in_id = in_json["webhook"]["id"]
        .as_str()
        .ok_or("missing incoming webhook id")?
        .to_string();
    let in_secret = in_json["raw_signing_secret"]
        .as_str()
        .ok_or("missing raw_signing_secret")?
        .to_string();
    let invoke_url = in_json["invoke_url"]
        .as_str()
        .ok_or("missing invoke_url")?
        .to_string();

    // Missing signature MUST be rejected with 401.
    let feishu_body = serde_json::to_vec(&json!({
        "msg_type": "text",
        "content": { "text": "Feishu alert: Room 301 projector lamp warning" }
    }))?;
    let unsigned = http_request_raw_bytes(
        server.addr,
        "POST",
        &invoke_url,
        &[("Content-Type", "application/json")],
        &feishu_body,
    )
    .await?;
    assert_eq!(unsigned.status, 401);

    // Signed Feishu payload posts message, broadcasts over WS, and triggers signed outgoing delivery!
    let feishu_sig = format!(
        "sha256={}",
        hmac_sha256_hex(in_secret.as_bytes(), &feishu_body)
    );
    let feishu_ok = http_request_raw_bytes(
        server.addr,
        "POST",
        &invoke_url,
        &[
            ("Content-Type", "application/json"),
            ("X-Workdeck-Signature-256", feishu_sig.as_str()),
        ],
        &feishu_body,
    )
    .await?;
    assert_eq!(feishu_ok.status, 200);
    assert_eq!(feishu_ok.json()?["ok"], true);

    let ws_evt1 = recv_ws_json(&mut ws).await?;
    assert_eq!(ws_evt1["type"], "message_created");
    assert!(ws_evt1["message"]["body"]
        .as_str()
        .is_some_and(|b| b.contains("Room 301 projector lamp warning")));

    // Signed DingTalk markdown payload via X-Hub-Signature-256 also normalizes cleanly!
    let dingtalk_body = serde_json::to_vec(&json!({
        "msgtype": "markdown",
        "markdown": {
            "title": "Build Pipeline",
            "text": "Release v0.4.0 signed APK ready"
        }
    }))?;
    let ding_sig = format!(
        "sha256={}",
        hmac_sha256_hex(in_secret.as_bytes(), &dingtalk_body)
    );
    let ding_ok = http_request_raw_bytes(
        server.addr,
        "POST",
        &invoke_url,
        &[
            ("Content-Type", "application/json"),
            ("X-Hub-Signature-256", ding_sig.as_str()),
        ],
        &dingtalk_body,
    )
    .await?;
    assert_eq!(ding_ok.status, 200);
    assert_eq!(ding_ok.json()?["ok"], true);

    // Wait briefly for both background outgoing deliveries to arrive at mock receiver.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let count = captured.lock().map(|g| g.len()).unwrap_or(0);
        if count >= 3 {
            break;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(format!("timed out waiting for outgoing webhooks; got {count}").into());
        }
        let _ = tokio::time::timeout(deadline - now, notify.notified()).await;
    }

    {
        let guard = captured.lock().map_err(|_| "lock poisoned")?;
        let posted: Vec<&CapturedWebhook> = guard
            .iter()
            .filter(|c| c.event == "message.posted")
            .collect();
        assert_eq!(posted.len(), 2);
        for item in posted {
            assert!(verify_webhook_signature(
                &out_secret,
                &item.body,
                &item.signature
            ));
        }
    }

    // Delete incoming webhook -> subsequent delivery returns 401.
    let del_in = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/webhooks/incoming/{in_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(del_in.status, 200);

    let after_del = http_request_raw_bytes(
        server.addr,
        "POST",
        &invoke_url,
        &[
            ("Content-Type", "application/json"),
            ("X-Workdeck-Signature-256", feishu_sig.as_str()),
        ],
        &feishu_body,
    )
    .await?;
    assert_eq!(after_del.status, 401);

    let del_out = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/webhooks/outgoing/{out_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(del_out.status, 200);

    rx_task.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_24_pluggable_llm_copilot_cordon_l2_gate_and_l3_hidden(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Local mock OpenAI-compatible Chat Completions endpoint capturing tools & auth headers.
    let seen_tools: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_auth: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let tools_clone = Arc::clone(&seen_tools);
    let auth_clone = Arc::clone(&seen_auth);

    let llm_app = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: AxumHeaderMap, Json(body): Json<Value>| {
            let tools_sink = Arc::clone(&tools_clone);
            let auth_sink = Arc::clone(&auth_clone);
            async move {
                if let Some(auth_val) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                    if let Ok(mut guard) = auth_sink.lock() {
                        *guard = Some(auth_val.to_string());
                    }
                }
                if let Some(tools) = body.get("tools").and_then(Value::as_array) {
                    if let Ok(mut guard) = tools_sink.lock() {
                        *guard = tools.clone();
                    }
                }

                let user_msg = body["messages"][1]["content"].as_str().unwrap_or("");
                if user_msg.contains("restart") {
                    Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": null,
                                "tool_calls": [{
                                    "id": "call_restart_1",
                                    "type": "function",
                                    "function": {
                                        "name": "panel__app__restart",
                                        "arguments": "{\"panel_id\":\"panel-room-301\"}"
                                    }
                                }]
                            }
                        }]
                    }))
                } else if user_msg.contains("hallucinate_l3") {
                    Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": null,
                                "tool_calls": [{
                                    "id": "call_l3_1",
                                    "type": "function",
                                    "function": {
                                        "name": "panel__factory__reset",
                                        "arguments": "{\"panel_id\":\"panel-room-301\"}"
                                    }
                                }]
                            }
                        }]
                    }))
                } else {
                    Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": "OK: mock LLM gateway operational."
                            }
                        }]
                    }))
                }
            }
        }),
    );

    let llm_listener = TcpListener::bind("127.0.0.1:0").await?;
    let llm_addr = llm_listener.local_addr()?;
    let llm_task = tokio::spawn(async move {
        let _ = axum::serve(llm_listener, llm_app).await;
    });

    let server = spawn_test_server().await?;

    // 2. Configure LLM provider and verify api_key redaction & preservation on partial PUT.
    let put_llm = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/llm",
        None,
        Some(&json!({
            "enabled": true,
            "provider_name": "Local Mock LLM",
            "base_url": format!("http://{llm_addr}/v1"),
            "model": "workdeck-mock-v1",
            "api_key": "sk-ephemeral-mock-token-42",
            "temperature": 0.2,
            "max_tokens": 512
        })),
    )
    .await?;
    assert_eq!(put_llm.status, 200);
    let llm_view = put_llm.json()?;
    assert_eq!(llm_view["enabled"], true);
    assert_eq!(llm_view["has_api_key"], true);
    assert!(!serde_json::to_string(&llm_view)?.contains("sk-ephemeral-mock-token-42"));

    // Updating temperature with blank api_key preserves existing secret.
    let put_keep = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/llm",
        None,
        Some(&json!({
            "temperature": 0.1,
            "api_key": ""
        })),
    )
    .await?;
    assert_eq!(put_keep.status, 200);
    assert_eq!(put_keep.json()?["has_api_key"], true);

    // 3. Check GET /api/copilot/status and POST /api/admin/llm/test.
    let copilot_status =
        http_request_with_cookie(server.addr, "GET", "/api/copilot/status", None, None).await?;
    assert_eq!(copilot_status.status, 200);
    let cs_json = copilot_status.json()?;
    assert_eq!(cs_json["llm_enabled"], true);
    assert_eq!(cs_json["provider_name"], "Local Mock LLM");
    assert_eq!(cs_json["model"], "workdeck-mock-v1");

    let test_llm =
        http_request_with_cookie(server.addr, "POST", "/api/admin/llm/test", None, None).await?;
    assert_eq!(test_llm.status, 200);
    assert_eq!(test_llm.json()?["ok"], true);
    assert_eq!(
        seen_auth.lock().ok().and_then(|g| g.clone()).as_deref(),
        Some("Bearer sk-ephemeral-mock-token-42")
    );

    // 4. Natural-language prompt routed to LLM returning L2 tool_call -> Cordon pauses with Ed25519 consent card!
    let l2_chat = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/copilot/chat",
        None,
        Some(&json!({ "prompt": "Please restart conference panel 301" })),
    )
    .await?;
    assert_eq!(l2_chat.status, 200);
    let l2_json = l2_chat.json()?;
    assert_eq!(l2_json["engine"], "llm");
    assert_eq!(l2_json["status"], "consent_required");
    assert_eq!(l2_json["action_invoked"], "panel.app.restart");
    assert!(l2_json["pending_consent"].is_object());
    assert_eq!(l2_json["card"]["payload"]["kind"], "approval_request");

    // 5. Verify Cordon tool schema exposed to LLM contains L0/L1/L2 tools and HIDES L3 panel.factory.reset!
    {
        let tools_guard = seen_tools.lock().map_err(|_| "lock poisoned")?;
        let names: Vec<&str> = tools_guard
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        assert!(names.contains(&"panel__app__restart"));
        assert!(names.contains(&"office__task__create"));
        assert!(
            !names.contains(&"panel__factory__reset"),
            "L3Forbidden action must NEVER be advertised to LLM tools"
        );
    }

    // 6. Even if a rogue LLM hallucinates an L3 tool call, Cordon hard-denies it!
    let l3_chat = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/copilot/chat",
        None,
        Some(&json!({ "prompt": "hallucinate_l3" })),
    )
    .await?;
    assert_eq!(l3_chat.status, 200);
    let l3_json = l3_chat.json()?;
    assert_eq!(l3_json["engine"], "llm");
    assert_eq!(l3_json["status"], "denied");
    assert_eq!(l3_json["action_invoked"], "panel.factory.reset");

    // 7. Slash commands stay deterministic even when LLM is enabled.
    let slash_chat = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/copilot/chat",
        None,
        Some(&json!({ "prompt": "/summary" })),
    )
    .await?;
    assert_eq!(slash_chat.status, 200);
    let slash_json = slash_chat.json()?;
    assert_eq!(slash_json["engine"], "deterministic");
    assert_eq!(slash_json["status"], "completed");

    // 8. Shut down mock LLM server -> Copilot falls back gracefully to deterministic engine!
    llm_task.abort();
    tokio::time::sleep(Duration::from_millis(40)).await;
    let fallback_chat = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/copilot/chat",
        None,
        Some(&json!({ "prompt": "工作区概览" })),
    )
    .await?;
    assert_eq!(fallback_chat.status, 200);
    let fb_json = fallback_chat.json()?;
    assert_eq!(fb_json["engine"], "deterministic_fallback");
    assert_eq!(fb_json["status"], "completed");

    // Audit chain stays intact across all LLM & fallback calls.
    let audit = http_request(server.addr, "GET", "/api/audit/verify", None).await?;
    assert_eq!(audit.status, 200);
    assert_eq!(serde_json::from_str::<Value>(&audit.body)?["valid"], true);
    Ok(())
}

fn parse_query_params_simple(url: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some((_, query)) = url.split_once('?') else {
        return map;
    };
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

#[tokio::test]
async fn e2e_25_oidc_pkce_callback_provisioning_and_backup_restore_and_metrics(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Local mock OIDC IdP enforcing RFC 7636 PKCE S256 verification and returning userinfo claims.
    let expected_challenge: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let expected_ch_clone = Arc::clone(&expected_challenge);

    let idp_app = Router::new()
        .route(
            "/oauth/token",
            post(move |body: Bytes| {
                let expected = Arc::clone(&expected_ch_clone);
                async move {
                    let form = String::from_utf8_lossy(&body);
                    let params = parse_query_params_simple(&format!("?{form}"));
                    let verifier = params.get("code_verifier").cloned().unwrap_or_default();
                    let secret = params.get("client_secret").cloned().unwrap_or_default();
                    let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
                    let want = expected.lock().ok().and_then(|g| g.clone());
                    if want.as_deref() != Some(computed.as_str())
                        || secret != "ephemeral-oidc-client-secret"
                    {
                        return (
                            axum::http::StatusCode::UNAUTHORIZED,
                            Json(json!({ "error": "invalid_grant" })),
                        );
                    }
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({
                            "access_token": "mock-oidc-access-token-77",
                            "token_type": "Bearer",
                            "expires_in": 3600
                        })),
                    )
                }
            }),
        )
        .route(
            "/oauth/userinfo",
            get(|headers: AxumHeaderMap| async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if auth != "Bearer mock-oidc-access-token-77" {
                    return (
                        axum::http::StatusCode::UNAUTHORIZED,
                        Json(json!({ "error": "invalid_token" })),
                    );
                }
                (
                    axum::http::StatusCode::OK,
                    Json(json!({
                        "sub": "oidc-sub-dana-42",
                        "email": "dana@example.com",
                        "name": "Dana Principal",
                        "groups": ["engineering", "workdeck-admins"]
                    })),
                )
            }),
        );

    let idp_listener = TcpListener::bind("127.0.0.1:0").await?;
    let idp_addr = idp_listener.local_addr()?;
    let idp_task = tokio::spawn(async move {
        let _ = axum::serve(idp_listener, idp_app).await;
    });

    // 2. Spin up persistent Workdeck server (--data-dir).
    let tmp = TempDataDir::new("oidc-restore-metrics")?;
    let server = spawn_server_with_config(true, Some(tmp.path().to_path_buf())).await?;

    // 3. Configure OIDC SSO via PUT /api/admin/sso and verify secret preservation.
    let sso_put = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/sso",
        None,
        Some(&json!({
            "enabled": true,
            "display_name": "Example Corp SSO",
            "issuer_url": format!("http://{idp_addr}"),
            "authorization_endpoint": format!("http://{idp_addr}/oauth/authorize"),
            "token_endpoint": format!("http://{idp_addr}/oauth/token"),
            "userinfo_endpoint": format!("http://{idp_addr}/oauth/userinfo"),
            "client_id": "workdeck-web-client",
            "client_secret": "ephemeral-oidc-client-secret",
            "scopes": ["openid", "email", "profile"],
            "default_role": "member",
            "admin_groups": ["workdeck-admins"],
            "auto_provision": true
        })),
    )
    .await?;
    assert_eq!(sso_put.status, 200);
    assert_eq!(sso_put.json()?["has_client_secret"], true);

    // Blank secret on subsequent PUT preserves existing client_secret.
    let sso_keep = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/sso",
        None,
        Some(&json!({ "client_secret": "" })),
    )
    .await?;
    assert_eq!(sso_keep.status, 200);
    assert_eq!(sso_keep.json()?["has_client_secret"], true);

    // /api/auth/status advertises OIDC display name & enabled status.
    let auth_status = http_request(server.addr, "GET", "/api/auth/status", None).await?;
    assert_eq!(auth_status.status, 200);
    let auth_status_json: Value = serde_json::from_str(&auth_status.body)?;
    assert_eq!(auth_status_json["oidc_enabled"], true);
    assert_eq!(auth_status_json["oidc_display_name"], "Example Corp SSO");

    // 4. Initiate OIDC PKCE flow via GET /api/auth/oidc/start.
    let start_resp =
        http_request_raw_bytes(server.addr, "GET", "/api/auth/oidc/start", &[], &[]).await?;
    assert_eq!(start_resp.status, 302);
    let location = start_resp
        .headers
        .get("location")
        .ok_or("missing Location header on oidc/start")?
        .clone();
    let tx_cookie = extract_cookie_pair(&start_resp)?;
    assert!(tx_cookie.starts_with("workdeck_oidc_tx="));

    let loc_params = parse_query_params_simple(&location);
    assert_eq!(
        loc_params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let state_param = loc_params
        .get("state")
        .ok_or("missing state in Location")?
        .clone();
    let challenge = loc_params
        .get("code_challenge")
        .ok_or("missing code_challenge in Location")?
        .clone();
    if let Ok(mut guard) = expected_challenge.lock() {
        *guard = Some(challenge);
    }

    // CSRF protection: callback without transaction cookie returns 401.
    let csrf_fail = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/auth/oidc/callback?code=auth-code-99&state={state_param}"),
        &[],
        &[],
    )
    .await?;
    assert_eq!(csrf_fail.status, 401);

    // Valid callback exchanges PKCE code_verifier, fetches userinfo, auto-provisions Admin Dana, sets session cookie!
    let cb_ok = http_request_raw_bytes(
        server.addr,
        "GET",
        &format!("/api/auth/oidc/callback?code=auth-code-99&state={state_param}"),
        &[("Cookie", tx_cookie.as_str())],
        &[],
    )
    .await?;
    assert_eq!(cb_ok.status, 302);
    assert_eq!(cb_ok.headers.get("location").map(String::as_str), Some("/"));
    let dana_cookie = extract_cookie_pair(&cb_ok)?;
    assert!(dana_cookie.starts_with("workdeck_session="));

    let dana_status = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/auth/status",
        Some(&dana_cookie),
        None,
    )
    .await?;
    assert_eq!(dana_status.status, 200);
    let ds_json = dana_status.json()?;
    assert_eq!(ds_json["user"]["email"], "dana@example.com");
    assert_eq!(ds_json["user"]["role"], "admin");
    assert_eq!(ds_json["user"]["sso_linked"], true);

    // 5. Provisioning bundle endpoint for Android conference panels.
    let prov = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/panels/provisioning-bundle",
        Some(&dana_cookie),
        Some(&json!({
            "panel_id": "panel-room-402",
            "room_name": "Boardroom 402"
        })),
    )
    .await?;
    assert_eq!(prov.status, 200);
    let prov_json = prov.json()?;
    assert_eq!(prov_json["bundle"]["schema"], "workdeck-panel-provision-v1");
    assert_eq!(prov_json["bundle"]["panel_id"], "panel-room-402");
    assert!(prov_json["adb_command"]
        .as_str()
        .is_some_and(|cmd| cmd.contains("dpm set-device-owner") && cmd.contains("panel-room-402")));

    // 6. Export verified backup, mutate workspace, reject tampered restore, then restore & compact!
    let export_resp = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/admin/export",
        Some(&dana_cookie),
        None,
    )
    .await?;
    assert_eq!(export_resp.status, 200);
    let backup: VerifiedBackupBundle = serde_json::from_slice(&export_resp.body_bytes)?;
    assert!(backup.verify_integrity());

    // Post ephemeral message that should disappear after restore.
    let mut_msg = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/messages",
        Some(&dana_cookie),
        Some(&json!({
            "channel": "#general",
            "body": "ephemeral-pre-restore-sentinel"
        })),
    )
    .await?;
    assert_eq!(mut_msg.status, 201);

    // Tampered SHA-256 MUST be rejected with 400.
    let mut tampered = backup.clone();
    tampered.sha256_hex = "0".repeat(64);
    let bad_restore = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/admin/restore",
        Some(&dana_cookie),
        Some(&serde_json::to_value(&tampered)?),
    )
    .await?;
    assert_eq!(bad_restore.status, 400);

    // Open /ws/workspace to verify `workspace_restored` broadcast AND live WS metrics count!
    let ws_url = format!("ws://{}/ws/workspace", server.addr);
    let mut ws_req = ws_url.as_str().into_client_request()?;
    ws_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    ws_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&dana_cookie)?);
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await?;
    let _ = recv_ws_json(&mut ws).await?; // initial presence_update

    let restore_ok = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/admin/restore",
        Some(&dana_cookie),
        Some(&serde_json::to_value(&backup)?),
    )
    .await?;
    assert_eq!(restore_ok.status, 200);
    let restore_json = restore_ok.json()?;
    assert_eq!(restore_json["restored"], true);
    assert_eq!(restore_json["stats"]["snapshot_exists"], true);

    let ws_restored = recv_ws_json(&mut ws).await?;
    assert_eq!(ws_restored["type"], "workspace_restored");

    let msgs_after = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/messages?channel=#general",
        Some(&dana_cookie),
        None,
    )
    .await?;
    assert_eq!(msgs_after.status, 200);
    assert!(!String::from_utf8(msgs_after.body_bytes)?.contains("ephemeral-pre-restore-sentinel"));

    // Storage inspection & compaction endpoints.
    let storage = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/admin/storage",
        Some(&dana_cookie),
        None,
    )
    .await?;
    assert_eq!(storage.status, 200);
    assert_eq!(storage.json()?["persistent"], true);

    let compact = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/admin/compact",
        Some(&dana_cookie),
        None,
    )
    .await?;
    assert_eq!(compact.status, 200);
    let compact_json = compact.json()?;
    assert_eq!(compact_json["persistent"], true);
    assert_eq!(compact_json["stats"]["journal_entries"], 0);
    assert!(
        compact_json["stats"]["snapshot_bytes"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );

    // 7. Prometheus GET /metrics exposition format with live WS connection active.
    let metrics = http_request_raw_bytes(server.addr, "GET", "/metrics", &[], &[]).await?;
    assert_eq!(metrics.status, 200);
    assert!(metrics
        .headers
        .get("content-type")
        .is_some_and(|ct| ct.contains("text/plain; version=0.0.4")));
    let metrics_text = String::from_utf8(metrics.body_bytes)?;
    assert!(metrics_text.contains("workdeck_users_total 4"));
    assert!(metrics_text.contains("workdeck_uptime_seconds "));
    assert!(metrics_text.contains("workdeck_http_requests_total "));
    assert!(metrics_text.contains("workdeck_ws_connections_active 1"));

    ws.close(None).await?;
    idp_task.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_26_domain_allowlist_self_registration_email_code_and_password_reset(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Demo workspace: verify initial invite_only registration policy on /api/auth/status.
    let server = spawn_test_server().await?;

    let status0 = http_request(server.addr, "GET", "/api/auth/status", None).await?;
    assert_eq!(status0.status, 200);
    let s0_json: Value = serde_json::from_str(&status0.body)?;
    assert_eq!(s0_json["registration_mode"], "invite_only");
    assert_eq!(s0_json["allowed_domains"], json!([]));
    assert_eq!(s0_json["require_email_verification"], true);

    // Invite-only blocks self-registration code requests.
    let blocked_code = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/register/request-code",
        None,
        Some(&json!({ "email": "newbie@example.com" })),
    )
    .await?;
    assert_eq!(blocked_code.status, 403);

    // 2. Admin switches registration policy to DomainAllowlist (example.com) with email verification.
    let put_policy = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/registration",
        None,
        Some(&json!({
            "mode": "domain_allowlist",
            "allowed_domains": ["example.com"],
            "require_email_verification": true,
            "default_role": "member"
        })),
    )
    .await?;
    assert_eq!(put_policy.status, 200);
    assert_eq!(put_policy.json()?["mode"], "domain_allowlist");

    let get_policy =
        http_request_with_cookie(server.addr, "GET", "/api/admin/registration", None, None).await?;
    assert_eq!(get_policy.status, 200);
    assert_eq!(
        get_policy.json()?["allowed_domains"],
        json!(["example.com"])
    );

    let status1 = http_request(server.addr, "GET", "/api/auth/status", None).await?;
    let s1_json: Value = serde_json::from_str(&status1.body)?;
    assert_eq!(s1_json["registration_mode"], "domain_allowlist");
    assert_eq!(s1_json["allowed_domains"], json!(["example.com"]));
    assert_eq!(s1_json["require_email_verification"], true);

    // Disallowed domain is rejected with 403.
    let wrong_domain = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/register/request-code",
        None,
        Some(&json!({ "email": "outsider@other.example.org" })),
    )
    .await?;
    assert_eq!(wrong_domain.status, 403);

    // Allowed domain succeeds and returns demo_code in --demo mode.
    let req_code = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/register/request-code",
        None,
        Some(&json!({ "email": "newbie@example.com" })),
    )
    .await?;
    assert_eq!(req_code.status, 200);
    let rc_json = req_code.json()?;
    assert_eq!(rc_json["sent"], true);
    assert_eq!(rc_json["delivery_mode"], "system_outbox");
    let reg_code = rc_json["demo_code"]
        .as_str()
        .ok_or("expected demo_code in --demo mode")?
        .to_string();
    assert_eq!(reg_code.len(), 6);

    // Register without verification_code -> 400; wrong code -> 400.
    let no_code = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/register",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "display_name": "Nora Newbie",
            "password": "initial-pass-2026"
        })),
    )
    .await?;
    assert_eq!(no_code.status, 400);

    let wrong_code_str = if reg_code == "000000" {
        "111111"
    } else {
        "000000"
    };
    let bad_code = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/register",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "display_name": "Nora Newbie",
            "password": "initial-pass-2026",
            "verification_code": wrong_code_str
        })),
    )
    .await?;
    assert_eq!(bad_code.status, 400);

    // Valid code registers user directly, issues HttpOnly session cookie!
    let reg_ok = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/register",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "display_name": "Nora Newbie",
            "password": "initial-pass-2026",
            "verification_code": reg_code
        })),
    )
    .await?;
    assert_eq!(reg_ok.status, 201);
    let reg_json = reg_ok.json()?;
    assert_eq!(reg_json["user"]["email"], "newbie@example.com");
    assert_eq!(reg_json["user"]["role"], "member");
    let newbie_cookie = extract_cookie_pair(&reg_ok)?;
    assert!(newbie_cookie.starts_with("workdeck_session="));

    // 3. Authenticated password change: wrong current password -> 401; valid -> 200.
    let bad_pw_change = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/password/change",
        Some(&newbie_cookie),
        Some(&json!({
            "current_password": "wrong-current-password",
            "new_password": "changed-pass-2026"
        })),
    )
    .await?;
    assert_eq!(bad_pw_change.status, 401);

    let ok_pw_change = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/password/change",
        Some(&newbie_cookie),
        Some(&json!({
            "current_password": "initial-pass-2026",
            "new_password": "changed-pass-2026"
        })),
    )
    .await?;
    assert_eq!(ok_pw_change.status, 200);
    assert_eq!(ok_pw_change.json()?["changed"], true);

    // Login with changed password yields a second active session cookie.
    let login_changed = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "password": "changed-pass-2026"
        })),
    )
    .await?;
    assert_eq!(login_changed.status, 200);
    let second_cookie = extract_cookie_pair(&login_changed)?;

    // 4. Password reset flow revokes ALL existing sessions for this user!
    let req_reset = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/password/request-reset",
        None,
        Some(&json!({ "email": "newbie@example.com" })),
    )
    .await?;
    assert_eq!(req_reset.status, 200);
    let reset_json = req_reset.json()?;
    assert_eq!(reset_json["sent"], true);
    let reset_code = reset_json["demo_code"]
        .as_str()
        .ok_or("expected demo_code for password reset in --demo mode")?
        .to_string();

    let confirm_reset = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/password/reset",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "code": reset_code,
            "new_password": "reset-final-pass-2026"
        })),
    )
    .await?;
    assert_eq!(confirm_reset.status, 200);
    assert_eq!(confirm_reset.json()?["reset"], true);

    // Both previous session cookies are immediately revoked (401)!
    let revoked1 =
        http_request_with_cookie(server.addr, "GET", "/api/mail", Some(&newbie_cookie), None)
            .await?;
    assert_eq!(revoked1.status, 401);
    let revoked2 =
        http_request_with_cookie(server.addr, "GET", "/api/mail", Some(&second_cookie), None)
            .await?;
    assert_eq!(revoked2.status, 401);

    // Old password rejected, new password succeeds cleanly!
    let old_pw_fail = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "password": "changed-pass-2026"
        })),
    )
    .await?;
    assert_eq!(old_pw_fail.status, 401);

    let new_pw_ok = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/login",
        None,
        Some(&json!({
            "email": "newbie@example.com",
            "password": "reset-final-pass-2026"
        })),
    )
    .await?;
    assert_eq!(new_pw_ok.status, 200);
    let fresh_cookie = extract_cookie_pair(&new_pw_ok)?;
    let authed_after =
        http_request_with_cookie(server.addr, "GET", "/api/mail", Some(&fresh_cookie), None)
            .await?;
    assert_eq!(authed_after.status, 200);

    // 5. Non-demo production server MUST NEVER leak demo_code in HTTP responses!
    let prod = spawn_server_with_config(false, None).await?;
    let setup = http_request_with_cookie(
        prod.addr,
        "POST",
        "/api/auth/setup",
        None,
        Some(&json!({
            "organization_name": "Prod Corp",
            "email": "owner@example.com",
            "display_name": "Prod Owner",
            "password": "prod-owner-pass-2026"
        })),
    )
    .await?;
    assert_eq!(setup.status, 201);
    let owner_cookie = extract_cookie_pair(&setup)?;

    let prod_policy = http_request_with_cookie(
        prod.addr,
        "PUT",
        "/api/admin/registration",
        Some(&owner_cookie),
        Some(&json!({
            "mode": "open",
            "require_email_verification": true
        })),
    )
    .await?;
    assert_eq!(prod_policy.status, 200);

    let prod_code = http_request_with_cookie(
        prod.addr,
        "POST",
        "/api/auth/register/request-code",
        None,
        Some(&json!({ "email": "alice.prod@example.com" })),
    )
    .await?;
    assert_eq!(prod_code.status, 200);
    let prod_code_text = String::from_utf8(prod_code.body_bytes.clone())?;
    assert!(!prod_code_text.contains("demo_code"));
    assert_eq!(prod_code.json()?["sent"], true);

    let prod_reset = http_request_with_cookie(
        prod.addr,
        "POST",
        "/api/auth/password/request-reset",
        None,
        Some(&json!({ "email": "owner@example.com" })),
    )
    .await?;
    assert_eq!(prod_reset.status, 200);
    let prod_reset_text = String::from_utf8(prod_reset.body_bytes.clone())?;
    assert!(!prod_reset_text.contains("demo_code"));
    assert_eq!(prod_reset.json()?["sent"], true);

    Ok(())
}

#[derive(Debug, Default, Clone)]
struct E2eSmtpMessageCapture {
    commands: Vec<String>,
    data_payloads: Vec<String>,
}

async fn spawn_e2e_mock_smtp(
    expected_user: &'static str,
    expected_pass: &'static str,
) -> Result<(u16, Arc<Mutex<E2eSmtpMessageCapture>>, JoinHandle<()>), Box<dyn std::error::Error>> {
    use tokio::io::{AsyncBufReadExt, BufReader};

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let capture = Arc::new(Mutex::new(E2eSmtpMessageCapture::default()));
    let cap_clone = Arc::clone(&capture);

    let expected_b64 = BASE64.encode(format!("\0{expected_user}\0{expected_pass}"));
    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let cap = Arc::clone(&cap_clone);
            let exp_auth = expected_b64.clone();
            tokio::spawn(async move {
                let (r_half, mut writer) = stream.into_split();
                let mut reader = BufReader::new(r_half);
                let _ = writer
                    .write_all(b"220 smtp.example.com ESMTP WorkdeckMock\r\n")
                    .await;
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                    if let Ok(mut g) = cap.lock() {
                        g.commands.push(trimmed.clone());
                    }
                    let upper = trimmed.to_ascii_uppercase();
                    if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                        let _ = writer
                            .write_all(b"250-smtp.example.com\r\n250 AUTH PLAIN\r\n")
                            .await;
                    } else if upper.starts_with("AUTH PLAIN ") {
                        if trimmed.strip_prefix("AUTH PLAIN ") == Some(exp_auth.as_str()) {
                            let _ = writer.write_all(b"235 Auth OK\r\n").await;
                        } else {
                            let _ = writer.write_all(b"535 Auth Failed\r\n").await;
                        }
                    } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") {
                        let _ = writer.write_all(b"250 OK\r\n").await;
                    } else if upper == "DATA" {
                        let _ = writer.write_all(b"354 Send message\r\n").await;
                        let mut data_buf = String::new();
                        loop {
                            line.clear();
                            match reader.read_line(&mut line).await {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {}
                            }
                            if line == ".\r\n" || line == ".\n" {
                                break;
                            }
                            data_buf.push_str(&line);
                        }
                        if let Ok(mut g) = cap.lock() {
                            g.data_payloads.push(data_buf);
                        }
                        let _ = writer.write_all(b"250 Queued OK\r\n").await;
                    } else if upper == "QUIT" {
                        let _ = writer.write_all(b"221 Bye\r\n").await;
                        break;
                    } else {
                        let _ = writer.write_all(b"500 Unknown\r\n").await;
                    }
                }
            });
        }
    });

    Ok((port, capture, handle))
}

#[tokio::test]
async fn e2e_27_enterprise_mail_internal_smtp_relay_ics_invite_and_mail_to_task(
) -> Result<(), Box<dyn std::error::Error>> {
    let (smtp_port, smtp_cap, smtp_task) =
        spawn_e2e_mock_smtp("relay@example.com", "smtp-ephemeral-secret").await?;
    let server = spawn_test_server().await?;

    // 1. Admin configures external SMTP pointing to local loopback mock SMTP server.
    let put_mail = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/mail-server",
        None,
        Some(&json!({
            "mode": "external_smtp",
            "primary_domain": "example.com",
            "from_address": "noreply@example.com",
            "from_name": "Workdeck Mail",
            "smtp_host": "127.0.0.1",
            "smtp_port": smtp_port,
            "smtp_tls": "plain_loopback",
            "smtp_username": "relay@example.com",
            "smtp_password": "smtp-ephemeral-secret"
        })),
    )
    .await?;
    assert_eq!(put_mail.status, 200);
    let put_text = String::from_utf8(put_mail.body_bytes.clone())?;
    assert!(!put_text.contains("smtp-ephemeral-secret"));
    assert_eq!(put_mail.json()?["mail_server"]["has_smtp_password"], true);

    // Preserving smtp_password when blank on subsequent PUT.
    let keep_pw = http_request_with_cookie(
        server.addr,
        "PUT",
        "/api/admin/mail-server",
        None,
        Some(&json!({ "smtp_password": "" })),
    )
    .await?;
    assert_eq!(keep_pw.status, 200);
    assert_eq!(keep_pw.json()?["mail_server"]["has_smtp_password"], true);

    // 2. Test SMTP connection via POST /api/admin/mail-server/test.
    let test_smtp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/admin/mail-server/test",
        None,
        Some(&json!({})),
    )
    .await?;
    assert_eq!(test_smtp.status, 200);
    let ts_json = test_smtp.json()?;
    assert_eq!(ts_json["ok"], true);
    assert!(ts_json["banner"]
        .as_str()
        .is_some_and(|b| b.contains("WorkdeckMock")));

    // 3. Save draft, then send mixed internal + external email consuming the draft!
    let draft_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mail/drafts",
        None,
        Some(&json!({
            "to": ["bob@example.com"],
            "subject": "WIP Quarterly Rollout",
            "body": "Draft body"
        })),
    )
    .await?;
    assert_eq!(draft_resp.status, 201);
    let draft_id = draft_resp.json()?["message"]["id"]
        .as_str()
        .ok_or("missing draft id")?
        .to_string();

    let send_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/mail/send",
        None,
        Some(&json!({
            "to": ["bob@example.com", "partner@example.org"],
            "subject": "Enterprise Rollout Plan",
            "body": "Hello team,\n.dot-stuffed-sentinel\nPlease review.",
            "draft_id": draft_id
        })),
    )
    .await?;
    assert_eq!(send_resp.status, 201);
    let send_json = send_resp.json()?;
    assert_eq!(send_json["external_delivery"]["status"], "sent_smtp");
    assert_eq!(send_json["message"]["delivery_status"], "sent_smtp");

    // Draft was removed on send.
    let drafts_after =
        http_request_with_cookie(server.addr, "GET", "/api/mail?folder=drafts", None, None).await?;
    assert_eq!(drafts_after.status, 200);
    assert!(drafts_after.json()?["messages"]
        .as_array()
        .is_some_and(|arr| !arr.iter().any(|m| m["id"] == draft_id)));

    // Verify real SMTP wire protocol capture!
    {
        let cap = smtp_cap.lock().map_err(|_| "smtp capture lock poisoned")?;
        assert!(cap.commands.iter().any(|c| c == "EHLO example.com"));
        assert!(cap.commands.iter().any(|c| c.starts_with("AUTH PLAIN ")));
        assert!(cap
            .commands
            .iter()
            .any(|c| c == "MAIL FROM:<noreply@example.com>"));
        assert!(cap
            .commands
            .iter()
            .any(|c| c == "RCPT TO:<partner@example.org>"));
        assert!(cap.commands.iter().any(|c| c == "DATA"));
        assert!(cap
            .data_payloads
            .iter()
            .any(|d| d.contains("\r\n..dot-stuffed-sentinel\r\n")));
    }

    // 4. Bob reads internal copy, stars it, converts Mail-to-Task, forwards to #general, and searches mail!
    let bob_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "bob@example.com" })),
    )
    .await?;
    assert_eq!(bob_switch.status, 200);
    let bob_cookie = extract_cookie_pair(&bob_switch)?;

    let bob_inbox = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/mail?folder=inbox&unread=true",
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(bob_inbox.status, 200);
    let bi_json = bob_inbox.json()?;
    assert!(bi_json["unread_count"].as_u64().unwrap_or(0) >= 1);
    let bob_mail = bi_json["messages"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|m| m["subject"] == "Enterprise Rollout Plan")
        })
        .ok_or("Bob did not receive internal email")?
        .clone();
    let bob_mail_id = bob_mail["id"]
        .as_str()
        .ok_or("missing bob mail id")?
        .to_string();

    let patch_mail = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/mail/{bob_mail_id}"),
        Some(&bob_cookie),
        Some(&json!({ "read": true, "starred": true })),
    )
    .await?;
    assert_eq!(patch_mail.status, 200);
    assert_eq!(patch_mail.json()?["message"]["starred"], true);

    let to_task = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/mail/{bob_mail_id}/to-task"),
        Some(&bob_cookie),
        Some(&json!({})),
    )
    .await?;
    assert_eq!(to_task.status, 201);
    let task_json = to_task.json()?;
    assert_eq!(task_json["task"]["title"], "Enterprise Rollout Plan");
    assert!(task_json["task"]["description"]
        .as_str()
        .is_some_and(|d| d.contains(&format!("workgraph://mail/{bob_mail_id}"))));

    let fwd = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/mail/{bob_mail_id}/forward-channel"),
        Some(&bob_cookie),
        Some(&json!({ "channel_id": "#general" })),
    )
    .await?;
    assert_eq!(fwd.status, 201);
    assert!(fwd.json()?["message"]["body"]
        .as_str()
        .is_some_and(|b| b.contains("Enterprise Rollout Plan")));

    // Global search includes authenticated user's mail!
    let search = http_request_with_cookie(
        server.addr,
        "GET",
        "/api/search?q=Rollout",
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(search.status, 200);
    assert!(search.json()?["hits"].as_array().is_some_and(|hits| hits
        .iter()
        .any(|h| h["kind"] == "mail" && h["id"] == bob_mail_id)));

    // 5. Calendar event with send_invites: true + GET /api/calendar/events/{id}/ics!
    let start = Utc::now() + ChronoDuration::hours(30);
    let end = start + ChronoDuration::hours(1);
    let cal_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/calendar/events",
        None,
        Some(&json!({
            "title": "Q4 Launch Readiness Sync",
            "description": "Review SMTP & DNS cutover",
            "attendee_ids": ["user-bob", "partner@example.org"],
            "start_at": start.to_rfc3339(),
            "end_at": end.to_rfc3339(),
            "send_invites": true
        })),
    )
    .await?;
    assert_eq!(cal_resp.status, 201);
    let event_id = cal_resp.json()?["event"]["id"]
        .as_str()
        .ok_or("missing event id")?
        .to_string();

    let ics_resp = http_request_with_cookie(
        server.addr,
        "GET",
        &format!("/api/calendar/events/{event_id}/ics"),
        None,
        None,
    )
    .await?;
    assert_eq!(ics_resp.status, 200);
    assert!(ics_resp
        .headers
        .get("content-type")
        .is_some_and(|ct| ct.contains("text/calendar")));
    let ics_text = String::from_utf8(ics_resp.body_bytes)?;
    assert!(ics_text.contains("BEGIN:VCALENDAR"));
    assert!(ics_text.contains("SUMMARY:Q4 Launch Readiness Sync"));

    // Verify SMTP server received multipart/mixed .ics invitation for external attendee!
    {
        let cap = smtp_cap.lock().map_err(|_| "smtp capture lock poisoned")?;
        assert!(cap
            .data_payloads
            .iter()
            .any(|d| d.contains("Content-Type: multipart/mixed;")
                && d.contains("Content-Type: text/calendar;")
                && d.contains("SUMMARY:Q4 Launch Readiness Sync")));
    }

    // Trash & permanently delete mail.
    let trash1 = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/mail/{bob_mail_id}"),
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(trash1.status, 200);
    assert_eq!(trash1.json()?["permanently_deleted"], false);

    let trash2 = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/mail/{bob_mail_id}"),
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(trash2.status, 200);
    assert_eq!(trash2.json()?["permanently_deleted"], true);

    smtp_task.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_28_team_drive_folders_files_and_message_read_receipts(
) -> Result<(), Box<dyn std::error::Error>> {
    let server = spawn_test_server().await?;

    // 1. Default 3 Shared Team Drive folders are pre-seeded.
    let folders0 =
        http_request_with_cookie(server.addr, "GET", "/api/drive/folders", None, None).await?;
    assert_eq!(folders0.status, 200);
    let f0_arr = folders0.json()?["folders"]
        .as_array()
        .ok_or("folders not array")?
        .clone();
    assert_eq!(f0_arr.len(), 3);

    // 2. Create custom folder, upload content-addressed blob, attach Drive file.
    let mk_folder = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/drive/folders",
        None,
        Some(&json!({
            "name": "Architecture Specs",
            "scope": "company"
        })),
    )
    .await?;
    assert_eq!(mk_folder.status, 201);
    let folder_id = mk_folder.json()?["folder"]["id"]
        .as_str()
        .ok_or("missing folder id")?
        .to_string();

    let upload = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/files",
        None,
        Some(&json!({
            "filename": "workdeck-v5-spec.txt",
            "content_type": "text/plain",
            "data_b64": BASE64.encode(b"Workdeck v0.5.0 clean-room architecture spec.")
        })),
    )
    .await?;
    assert_eq!(upload.status, 201);
    let blob = upload.json()?["file"].clone();

    let add_file = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/drive/files",
        None,
        Some(&json!({
            "folder_id": folder_id,
            "blob_id": blob["blob_id"],
            "filename": blob["filename"],
            "content_type": blob["content_type"],
            "size_bytes": blob["size_bytes"],
            "sha256_hex": blob["sha256_hex"],
            "description": "Initial v0.5.0 engineering blueprint"
        })),
    )
    .await?;
    assert_eq!(add_file.status, 201);
    let file_id = add_file.json()?["file"]["id"]
        .as_str()
        .ok_or("missing drive file id")?
        .to_string();

    // List files in folder & search Team Drive via /api/search!
    let list_files = http_request_with_cookie(
        server.addr,
        "GET",
        &format!("/api/drive/files?folder_id={folder_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(list_files.status, 200);
    assert_eq!(
        list_files.json()?["files"].as_array().map(Vec::len),
        Some(1)
    );

    let search =
        http_request_with_cookie(server.addr, "GET", "/api/search?q=blueprint", None, None).await?;
    assert_eq!(search.status, 200);
    assert!(search.json()?["hits"].as_array().is_some_and(|hits| {
        hits.iter()
            .any(|h| h["kind"] == "drive_file" && h["id"] == file_id)
    }));

    // Non-empty folder cannot be deleted (409 Conflict).
    let del_nonempty = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/drive/folders/{folder_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(del_nonempty.status, 409);

    // Move file into Company Shared and update description via PATCH /api/drive/files/{id}.
    let moved = http_request_with_cookie(
        server.addr,
        "PATCH",
        &format!("/api/drive/files/{file_id}"),
        None,
        Some(&json!({
            "folder_id": "folder-company-shared",
            "description": "Approved company-wide blueprint"
        })),
    )
    .await?;
    assert_eq!(moved.status, 200);
    let moved_json = moved.json()?;
    assert_eq!(moved_json["file"]["folder_id"], "folder-company-shared");
    assert_eq!(
        moved_json["file"]["description"],
        "Approved company-wide blueprint"
    );

    // Now the empty custom folder deletes cleanly, followed by file deletion.
    let del_folder = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/drive/folders/{folder_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(del_folder.status, 200);
    assert_eq!(del_folder.json()?["deleted"], true);

    let del_file = http_request_with_cookie(
        server.addr,
        "DELETE",
        &format!("/api/drive/files/{file_id}"),
        None,
        None,
    )
    .await?;
    assert_eq!(del_file.status, 200);
    assert_eq!(del_file.json()?["deleted"], true);

    // 3. Message Read Receipts + live /ws/workspace `message_read` broadcast!
    let ws_url = format!("ws://{}/ws/workspace", server.addr);
    let mut ws_req = ws_url.as_str().into_client_request()?;
    ws_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://{}", server.addr))?,
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await?;
    let _ = recv_ws_json(&mut ws).await?; // initial presence_update

    let msg_resp = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/messages",
        None,
        Some(&json!({
            "channel": "#general",
            "body": "Please acknowledge receipt of the v0.5.0 cutover notice."
        })),
    )
    .await?;
    assert_eq!(msg_resp.status, 201);
    let msg_id = msg_resp.json()?["message"]["id"]
        .as_str()
        .ok_or("missing message id")?
        .to_string();
    let _ = recv_ws_json(&mut ws).await?; // message_created

    let bob_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "bob@example.com" })),
    )
    .await?;
    let bob_cookie = extract_cookie_pair(&bob_switch)?;

    let read_bob = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/messages/{msg_id}/read"),
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(read_bob.status, 200);
    assert_eq!(
        read_bob.json()?["read_by"],
        json!(["user-alice", "user-bob"])
    );

    let ws_read_evt = recv_ws_json(&mut ws).await?;
    assert_eq!(ws_read_evt["type"], "message_read");
    assert_eq!(ws_read_evt["message_id"], msg_id);
    assert_eq!(ws_read_evt["read_by"], json!(["user-alice", "user-bob"]));

    // Re-marking as Bob is idempotent (no duplicate entry), while Carol appends cleanly.
    let read_bob_again = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/messages/{msg_id}/read"),
        Some(&bob_cookie),
        None,
    )
    .await?;
    assert_eq!(read_bob_again.status, 200);
    assert_eq!(
        read_bob_again.json()?["read_by"],
        json!(["user-alice", "user-bob"])
    );

    let carol_switch = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/auth/demo-switch",
        None,
        Some(&json!({ "email": "carol@example.com" })),
    )
    .await?;
    let carol_cookie = extract_cookie_pair(&carol_switch)?;
    let read_carol = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/messages/{msg_id}/read"),
        Some(&carol_cookie),
        None,
    )
    .await?;
    assert_eq!(read_carol.status, 200);
    assert_eq!(
        read_carol.json()?["read_by"],
        json!(["user-alice", "user-bob", "user-carol"])
    );

    ws.close(None).await?;
    Ok(())
}

#[tokio::test]
async fn e2e_29_infra_domain_dns_audit_l2_apply_with_mock_webhook_push_and_dkim_rotation(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Local mock DNS Webhook API verifying HMAC-SHA256 signatures and recording pushed records.
    let pushed_batches: Arc<Mutex<Vec<(Value, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let pb_clone = Arc::clone(&pushed_batches);
    let dns_app = Router::new().route(
        "/dns-sync",
        post(move |headers: AxumHeaderMap, body: Bytes| {
            let store = Arc::clone(&pb_clone);
            async move {
                let sig = headers
                    .get("x-workdeck-signature-256")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let sig_ok = verify_webhook_signature("dns-webhook-secret-99", &body, sig);
                if let Ok(parsed) = serde_json::from_slice::<Value>(&body) {
                    if let Ok(mut guard) = store.lock() {
                        guard.push((parsed, sig_ok));
                    }
                }
                (axum::http::StatusCode::OK, Json(json!({ "synced": true })))
            }
        }),
    );
    let dns_listener = TcpListener::bind("127.0.0.1:0").await?;
    let dns_addr = dns_listener.local_addr()?;
    let dns_task = tokio::spawn(async move {
        let _ = axum::serve(dns_listener, dns_app).await;
    });

    let server = spawn_test_server().await?;

    // 2. Configure demo domain `dom-example-com` to push reconciled records to our mock DNS webhook.
    let upsert_dom = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/infra/domains",
        None,
        Some(&json!({
            "id": "dom-example-com",
            "domain": "example.com",
            "dns_provider": "webhook_api",
            "api_endpoint": format!("http://{dns_addr}/dns-sync"),
            "zone_id": "zone-demo-example",
            "api_token": "dns-webhook-secret-99",
            "primary_host_ip": "198.51.100.10",
            "auto_tls": true,
            "mail_enabled": true
        })),
    )
    .await?;
    assert_eq!(upsert_dom.status, 201);
    let upsert_text = String::from_utf8(upsert_dom.body_bytes.clone())?;
    assert!(!upsert_text.contains("dns-webhook-secret-99"));
    assert_eq!(upsert_dom.json()?["domain"]["has_api_token"], true);

    // 3. L0 Audit: demo `example.com` scores 80/100 (missing _dmarc TXT).
    let audit0 = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/infra/domains/dom-example-com/audit",
        None,
        None,
    )
    .await?;
    assert_eq!(audit0.status, 200);
    let a0_json = audit0.json()?;
    assert_eq!(a0_json["audit"]["health_score"], 80);
    assert_eq!(a0_json["audit"]["dmarc_ok"], false);
    assert_eq!(a0_json["audit"]["missing_records"][0]["name"], "_dmarc");

    // 4. L2 Apply DNS: pauses for Ed25519 human approval -> resolving reaches 100/100 AND pushes webhook!
    let apply_req = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/infra/domains/dom-example-com/apply-dns",
        None,
        None,
    )
    .await?;
    assert_eq!(apply_req.status, 202);
    let apply_json = apply_req.json()?;
    assert_eq!(apply_json["status"], "consent_required");
    let apply_req_id = apply_json["prompt"]["requestId"]
        .as_str()
        .ok_or("missing apply_dns requestId")?
        .to_string();

    let resolve_apply = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/consents/{apply_req_id}/resolve"),
        None,
        Some(&json!({ "approved": true })),
    )
    .await?;
    assert_eq!(resolve_apply.status, 200);
    let ra_json = resolve_apply.json()?;
    assert_eq!(ra_json["status"], "approved");
    assert_eq!(ra_json["response"]["output"]["audit"]["health_score"], 100);
    assert_eq!(ra_json["response"]["output"]["audit"]["dmarc_ok"], true);
    assert_eq!(ra_json["dns_push"]["remote_synced"], true);
    assert_eq!(ra_json["dns_push"]["pushed_count"], 1);

    // Verify mock DNS webhook received HMAC-SHA256-verified `_dmarc` record!
    {
        let batches = pushed_batches.lock().map_err(|_| "dns lock poisoned")?;
        assert_eq!(batches.len(), 1);
        assert!(
            batches[0].1,
            "DNS webhook HMAC-SHA256 signature must verify"
        );
        assert_eq!(batches[0].0["domain"], "example.com");
        assert_eq!(batches[0].0["records"][0]["name"], "_dmarc");
    }

    // 5. L2 Rotate DKIM: increments selector workdeck1 -> workdeck2 and pushes DKIM record!
    let rot_req = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/infra/domains/dom-example-com/rotate-dkim",
        None,
        None,
    )
    .await?;
    assert_eq!(rot_req.status, 202);
    let rot_req_id = rot_req.json()?["prompt"]["requestId"]
        .as_str()
        .ok_or("missing rotate_dkim requestId")?
        .to_string();

    let resolve_rot = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/consents/{rot_req_id}/resolve"),
        None,
        Some(&json!({ "approved": true })),
    )
    .await?;
    assert_eq!(resolve_rot.status, 200);
    let rr_json = resolve_rot.json()?;
    assert_eq!(rr_json["status"], "approved");
    assert_eq!(rr_json["response"]["output"]["new_selector"], "workdeck2");
    assert_eq!(
        rr_json["response"]["output"]["dkim_record"]["name"],
        "workdeck2._domainkey"
    );
    assert_eq!(rr_json["dns_push"]["remote_synced"], true);

    {
        let batches = pushed_batches.lock().map_err(|_| "dns lock poisoned")?;
        assert_eq!(batches.len(), 2);
        assert!(batches[1].1);
        assert_eq!(batches[1].0["records"][0]["name"], "workdeck2._domainkey");
    }

    // 6. L3 Forbidden: infra.domain.delete_zone MUST be hard-denied with 403!
    let l3_del = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/infra/invoke",
        None,
        Some(&json!({
            "action": "infra.domain.delete_zone",
            "params": { "domain": "example.com" }
        })),
    )
    .await?;
    assert_eq!(l3_del.status, 403);
    assert_eq!(l3_del.json()?["code"], "forbidden_action");

    // 7. SHA-256 hash-chained Cordon audit log remains valid!
    let audit_verify = http_request(server.addr, "GET", "/api/audit/verify", None).await?;
    assert_eq!(audit_verify.status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&audit_verify.body)?["valid"],
        true
    );

    dns_task.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_30_infra_server_live_probe_and_waybook_domain_mail_setup_sop(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Local mock edge server exposing /healthz and signed maintenance /hook.
    let hook_capture: Arc<Mutex<Option<(Value, bool)>>> = Arc::new(Mutex::new(None));
    let hc_clone = Arc::clone(&hook_capture);
    let edge_app = Router::new()
        .route(
            "/healthz",
            get(|| async { (axum::http::StatusCode::OK, "ok") }),
        )
        .route(
            "/hook",
            post(move |headers: AxumHeaderMap, body: Bytes| {
                let store = Arc::clone(&hc_clone);
                async move {
                    let sig = headers
                        .get("x-workdeck-signature-256")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let valid = verify_webhook_signature("srv-hook-secret-77", &body, sig);
                    if let Ok(parsed) = serde_json::from_slice::<Value>(&body) {
                        if let Ok(mut g) = store.lock() {
                            *g = Some((parsed, valid));
                        }
                    }
                    (axum::http::StatusCode::OK, Json(json!({ "ok": true })))
                }
            }),
        );
    let edge_listener = TcpListener::bind("127.0.0.1:0").await?;
    let edge_addr = edge_listener.local_addr()?;
    let edge_task = tokio::spawn(async move {
        let _ = axum::serve(edge_listener, edge_app).await;
    });

    let server = spawn_test_server().await?;

    // 2. Register managed server with loopback health_url + signed agent_hook_url.
    let add_srv = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/infra/servers",
        None,
        Some(&json!({
            "name": "Local Edge Proxy",
            "role": "web_proxy",
            "host": "127.0.0.1",
            "port": edge_addr.port(),
            "health_url": format!("http://{edge_addr}/healthz"),
            "agent_hook_url": format!("http://{edge_addr}/hook"),
            "agent_hook_secret": "srv-hook-secret-77",
            "tls_enabled": false,
            "notes": "Loopback probe & hook verification node"
        })),
    )
    .await?;
    assert_eq!(add_srv.status, 201);
    let srv_text = String::from_utf8(add_srv.body_bytes.clone())?;
    assert!(!srv_text.contains("srv-hook-secret-77"));
    let srv_json = add_srv.json()?;
    assert_eq!(srv_json["server"]["has_agent_hook_secret"], true);
    let srv_id = srv_json["server"]["id"]
        .as_str()
        .ok_or("missing server id")?
        .to_string();

    // 3. Live HTTP probe records Healthy status & latency!
    let probe_resp = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/infra/servers/{srv_id}/probe"),
        None,
        None,
    )
    .await?;
    assert_eq!(probe_resp.status, 200);
    let p_json = probe_resp.json()?;
    assert_eq!(p_json["probe"]["status"], "healthy");
    assert_eq!(p_json["server"]["status"], "healthy");
    assert!(p_json["server"]["last_latency_ms"].as_u64().is_some());

    // 4. L2 restart-service -> approve consent -> executes signed maintenance webhook!
    let restart_req = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/infra/servers/{srv_id}/restart-service"),
        None,
        Some(&json!({ "service": "caddy", "reason": "reload TLS config" })),
    )
    .await?;
    assert_eq!(restart_req.status, 202);
    let restart_req_id = restart_req.json()?["prompt"]["requestId"]
        .as_str()
        .ok_or("missing restart requestId")?
        .to_string();

    let resolve_restart = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/consents/{restart_req_id}/resolve"),
        None,
        Some(&json!({ "approved": true })),
    )
    .await?;
    assert_eq!(resolve_restart.status, 200);
    assert_eq!(resolve_restart.json()?["hook_result"]["ok"], true);
    {
        let cap = hook_capture
            .lock()
            .map_err(|_| "hook lock poisoned")?
            .clone()
            .ok_or("maintenance hook was not called")?;
        assert!(cap.1, "maintenance hook HMAC-SHA256 signature must verify");
        assert_eq!(cap.0["action"], "restart_service");
        assert_eq!(cap.0["service"], "caddy");
    }

    // 5. Run Living SOP `infra-domain-mail-setup` via POST /api/sops/run -> suspends -> resumes!
    let sop_start = http_request_with_cookie(
        server.addr,
        "POST",
        "/api/sops/run",
        None,
        Some(&json!({
            "sop_id": "infra-domain-mail-setup",
            "target": "example.com"
        })),
    )
    .await?;
    assert_eq!(sop_start.status, 200);
    let ss_json = sop_start.json()?;
    assert_eq!(ss_json["suspended"], true);
    assert_eq!(
        ss_json["trace"]["state"]["suspended"]["step_id"],
        "approve_dns_apply"
    );
    let run_id = ss_json["trace"]["run_id"]
        .as_str()
        .ok_or("missing SOP run_id")?
        .to_string();

    // Pending SOPs lists the suspended run.
    let pending =
        http_request_with_cookie(server.addr, "GET", "/api/sop/pending", None, None).await?;
    assert_eq!(pending.status, 200);
    assert!(pending.json()?["pending"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|cp| cp["run_id"] == run_id)));

    // Approve human gate -> SOP executes apply_dns with single-use Ed25519 ticket and completes!
    let sop_resume = http_request_with_cookie(
        server.addr,
        "POST",
        &format!("/api/sop/runs/{run_id}/resume"),
        None,
        Some(&json!({
            "approved": true,
            "note": "Approved DMARC & DNS cutover for example.com"
        })),
    )
    .await?;
    assert_eq!(sop_resume.status, 200);
    let sr_json = sop_resume.json()?;
    assert_eq!(sr_json["suspended"], false);
    assert_eq!(sr_json["trace"]["state"], "completed");

    // Managed domain `example.com` now scores 100/100!
    let domains_after =
        http_request_with_cookie(server.addr, "GET", "/api/infra/domains", None, None).await?;
    assert_eq!(domains_after.status, 200);
    let dom_example = domains_after.json()?["domains"]
        .as_array()
        .and_then(|arr| arr.iter().find(|d| d["domain"] == "example.com"))
        .ok_or("example.com missing")?
        .clone();
    assert_eq!(dom_example["last_audit"]["health_score"], 100);
    assert_eq!(dom_example["last_audit"]["dmarc_ok"], true);

    // Audit chain stays 100% cryptographically intact!
    let verify = http_request(server.addr, "GET", "/api/audit/verify", None).await?;
    assert_eq!(verify.status, 200);
    assert_eq!(serde_json::from_str::<Value>(&verify.body)?["valid"], true);

    edge_task.abort();
    Ok(())
}
