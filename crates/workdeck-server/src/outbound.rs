//! Pure-Rust bounded outbound HTTP/1.1 + TLS client, signed outgoing webhook dispatcher,
//! and pluggable OpenAI-compatible LLM chat completions client.
//!
//! All network calls enforce strict connect/read timeouts (`DEFAULT_OUTBOUND_TIMEOUT`, 10s)
//! and bounded response collection (`MAX_OUTBOUND_RESPONSE_BYTES`, 1 MiB) without spawning
//! external processes or leaking authorization headers into error messages.

use std::time::{Duration, Instant};

use bytes::Bytes;
use chrono::Utc;
use http_body_util::{BodyExt, Full};
use hyper::header::{HeaderName, HeaderValue};
use hyper::{Method, Request, Uri};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tokio::net::TcpStream;
use uuid::Uuid;
use workdeck_core::{
    hmac_sha256_hex, validate_llm_base_url, validate_outgoing_webhook_url, LlmProviderConfig,
    OutgoingWebhook, WebhookDeliveryRecord,
};

use crate::app::ServerState;

/// Default total timeout applied to outbound HTTP/HTTPS requests (10 seconds).
pub const DEFAULT_OUTBOUND_TIMEOUT: Duration = Duration::from_secs(10);

/// Hard maximum outbound HTTP response body size collected into memory (1 MiB).
pub const MAX_OUTBOUND_RESPONSE_BYTES: usize = 1024 * 1024;

const OUTBOUND_USER_AGENT: &str = concat!("workdeck-server/", env!("CARGO_PKG_VERSION"));

const COPILOT_SYSTEM_PROMPT: &str = "You are Workdeck Copilot, an Agent-Native enterprise \
workspace and Android conference panel operations assistant. When the user requests a workspace \
or conference panel action, invoke the matching provided Cordon function tool with accurate JSON \
arguments. Never invent unavailable tools or fabricate action execution results.";

/// Bounded HTTP response captured by [`send_http_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundResponse {
    /// Numeric HTTP status code (e.g., `200`, `404`, `502`).
    pub status: u16,
    /// Raw response body bytes (bounded to [`MAX_OUTBOUND_RESPONSE_BYTES`]).
    pub body: Vec<u8>,
    /// End-to-end round-trip latency in milliseconds.
    pub latency_ms: u64,
}

/// Parsed completion outcome returned by [`call_openai_compatible_chat`].
#[derive(Debug, Clone, PartialEq)]
pub enum LlmChatOutcome {
    /// The response requires a new plan before any tool can run.
    Replan,
    /// Assistant replied directly with plain text or Markdown.
    Text(String),
    /// Assistant requested execution of a Cordon function tool (still gated by Cordon L0-L3).
    ToolCall {
        /// Tool function name (encoded `office__task__create` or canonical `office.task.create`).
        name: String,
        /// Structured JSON object arguments for the tool.
        arguments: Value,
    },
}

/// Executes a bounded-timeout, bounded-response HTTP/1.1 or HTTPS (TLS) request using
/// `hyper`, `hyper_util::rt::TokioIo`, `http_body_util`, `tokio::net::TcpStream`, and
/// `tokio_native_tls::TlsConnector`.
pub async fn send_http_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body_opt: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<OutboundResponse, String> {
    let http_method = Method::from_bytes(method.trim().as_bytes())
        .map_err(|err| format!("invalid HTTP method '{method}': {err}"))?;

    let uri: Uri = url
        .trim()
        .parse()
        .map_err(|err| format!("invalid outbound URL: {err}"))?;

    let scheme = uri
        .scheme_str()
        .ok_or_else(|| "outbound URL missing scheme".to_string())?
        .to_ascii_lowercase();
    let is_https = match scheme.as_str() {
        "http" => false,
        "https" => true,
        other => {
            return Err(format!(
                "unsupported outbound URL scheme '{other}'; only http and https are permitted"
            ));
        }
    };

    let host_uri = uri
        .host()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "outbound URL missing host".to_string())?
        .to_string();
    let raw_host = host_uri
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let default_port = if is_https { 443 } else { 80 };
    let port = uri.port_u16().unwrap_or(default_port);
    let host_header = if port == default_port {
        host_uri.clone()
    } else {
        format!("{host_uri}:{port}")
    };

    let path_and_query = uri
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());

    let mut req_builder = Request::builder()
        .method(http_method)
        .uri(path_and_query)
        .header(hyper::header::HOST, host_header)
        .header(hyper::header::USER_AGENT, OUTBOUND_USER_AGENT)
        .header(hyper::header::CONNECTION, "close");

    for &(name, value) in headers {
        let header_name = HeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|err| format!("invalid outbound header name '{name}': {err}"))?;
        let header_val = HeaderValue::from_str(value)
            .map_err(|_| format!("invalid outbound header value for '{name}'"))?;
        req_builder = req_builder.header(header_name, header_val);
    }

    let body_bytes = Bytes::from(body_opt.unwrap_or_default());
    let request = req_builder
        .body(Full::new(body_bytes))
        .map_err(|err| format!("failed to build outbound HTTP request: {err}"))?;

    let started = Instant::now();
    let effective_timeout = if timeout.is_zero() {
        DEFAULT_OUTBOUND_TIMEOUT
    } else {
        timeout
    };

    let response_result = tokio::time::timeout(effective_timeout, async {
        let tcp = TcpStream::connect((raw_host.as_str(), port))
            .await
            .map_err(|err| format!("outbound TCP connect failed: {err}"))?;

        let response = if is_https {
            let native_tls_connector = native_tls::TlsConnector::new()
                .map_err(|err| format!("failed to initialize TLS connector: {err}"))?;
            let tls_connector = tokio_native_tls::TlsConnector::from(native_tls_connector);
            let tls_stream = tls_connector
                .connect(&raw_host, tcp)
                .await
                .map_err(|err| format!("outbound TLS handshake failed: {err}"))?;

            let io = TokioIo::new(tls_stream);
            let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .map_err(|err| format!("outbound HTTPS HTTP/1.1 handshake failed: {err}"))?;
            let driver = tokio::spawn(async move {
                let _ = conn.await;
            });
            let resp = sender
                .send_request(request)
                .await
                .map_err(|err| format!("outbound HTTPS request failed: {err}"))?;
            let collected = collect_bounded_response(resp).await;
            driver.abort();
            collected?
        } else {
            let io = TokioIo::new(tcp);
            let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .map_err(|err| format!("outbound HTTP/1.1 handshake failed: {err}"))?;
            let driver = tokio::spawn(async move {
                let _ = conn.await;
            });
            let resp = sender
                .send_request(request)
                .await
                .map_err(|err| format!("outbound HTTP request failed: {err}"))?;
            let collected = collect_bounded_response(resp).await;
            driver.abort();
            collected?
        };

        Ok::<(u16, Vec<u8>), String>(response)
    })
    .await;

    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match response_result {
        Ok(Ok((status, body))) => Ok(OutboundResponse {
            status,
            body,
            latency_ms,
        }),
        Ok(Err(err)) => Err(err),
        Err(_) => Err(format!(
            "outbound HTTP request timed out after {} ms",
            effective_timeout.as_millis()
        )),
    }
}

async fn collect_bounded_response(
    resp: hyper::Response<hyper::body::Incoming>,
) -> Result<(u16, Vec<u8>), String> {
    let status = resp.status().as_u16();
    let mut body = resp.into_body();
    let mut collected = Vec::new();

    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|err| format!("outbound response read error: {err}"))?;
        if let Some(chunk) = frame.data_ref() {
            let next_len = collected.len().saturating_add(chunk.len());
            if next_len > MAX_OUTBOUND_RESPONSE_BYTES {
                return Err(format!(
                    "outbound HTTP response exceeded {MAX_OUTBOUND_RESPONSE_BYTES} byte limit"
                ));
            }
            collected.extend_from_slice(chunk);
        }
    }

    Ok((status, collected))
}

/// Delivers a single HMAC-SHA256 signed JSON event to `webhook` and returns the
/// corresponding [`WebhookDeliveryRecord`].
///
/// Re-checks SSRF policy via [`validate_outgoing_webhook_url`] before opening any socket.
pub async fn deliver_single_outgoing_webhook(
    webhook: &OutgoingWebhook,
    event_type: &str,
    payload: &Value,
    allow_local_webhooks: bool,
) -> WebhookDeliveryRecord {
    let delivery_id = format!("wh-del-{}", Uuid::new_v4());
    let started = Instant::now();

    if let Err(err) = validate_outgoing_webhook_url(&webhook.url, allow_local_webhooks) {
        return WebhookDeliveryRecord {
            id: delivery_id,
            webhook_id: webhook.id.clone(),
            event_type: event_type.to_string(),
            target_url: webhook.url.clone(),
            status_code: None,
            ok: false,
            error: Some(err.to_string()),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            delivered_at: Utc::now(),
        };
    }

    let envelope = json!({
        "id": delivery_id,
        "event": event_type,
        "timestamp": Utc::now().to_rfc3339(),
        "payload": payload,
    });

    let body_bytes = match serde_json::to_vec(&envelope) {
        Ok(b) => b,
        Err(err) => {
            return WebhookDeliveryRecord {
                id: delivery_id,
                webhook_id: webhook.id.clone(),
                event_type: event_type.to_string(),
                target_url: webhook.url.clone(),
                status_code: None,
                ok: false,
                error: Some(format!("failed to serialize webhook payload: {err}")),
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                delivered_at: Utc::now(),
            };
        }
    };

    let sig_hex = hmac_sha256_hex(webhook.signing_secret.as_bytes(), &body_bytes);
    let sig_header = format!("sha256={sig_hex}");

    let headers = [
        ("Content-Type", "application/json"),
        ("X-Workdeck-Event", event_type),
        ("X-Workdeck-Delivery", delivery_id.as_str()),
        ("X-Workdeck-Signature-256", sig_header.as_str()),
    ];

    match send_http_request(
        "POST",
        &webhook.url,
        &headers,
        Some(body_bytes),
        DEFAULT_OUTBOUND_TIMEOUT,
    )
    .await
    {
        Ok(resp) => {
            let ok = (200..300).contains(&resp.status);
            let error = if ok {
                None
            } else {
                Some(format!("remote endpoint returned HTTP {}", resp.status))
            };
            WebhookDeliveryRecord {
                id: delivery_id,
                webhook_id: webhook.id.clone(),
                event_type: event_type.to_string(),
                target_url: webhook.url.clone(),
                status_code: Some(resp.status),
                ok,
                error,
                latency_ms: resp.latency_ms,
                delivered_at: Utc::now(),
            }
        }
        Err(err) => WebhookDeliveryRecord {
            id: delivery_id,
            webhook_id: webhook.id.clone(),
            event_type: event_type.to_string(),
            target_url: webhook.url.clone(),
            status_code: None,
            ok: false,
            error: Some(err),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            delivered_at: Utc::now(),
        },
    }
}

/// Dispatches a signed workspace event to all matching active outgoing webhooks in a
/// non-blocking background Tokio task and records each [`WebhookDeliveryRecord`] in
/// `state.core`.
pub fn dispatch_outgoing_webhooks(state: ServerState, event_type: String, payload: Value) {
    let targets = match state.core.matching_outgoing_webhooks(&event_type) {
        Ok(list) if !list.is_empty() => list,
        _ => return,
    };

    let allow_local = state.allow_local_webhooks;
    tokio::spawn(async move {
        for webhook in targets {
            let record =
                deliver_single_outgoing_webhook(&webhook, &event_type, &payload, allow_local).await;
            let _ = state.core.record_webhook_delivery(record);
        }
        let _ = state.persist_snapshot();
    });
}

/// Calls `<base_url>/chat/completions` on an OpenAI-compatible LLM provider with the
/// Cordon-filtered `tools` schema and parses either a direct text reply or a structured
/// function tool call.
pub async fn call_openai_compatible_chat(
    config: &LlmProviderConfig,
    user_prompt: &str,
    tools: &[Value],
) -> Result<LlmChatOutcome, String> {
    validate_llm_base_url(&config.base_url).map_err(|err| err.to_string())?;
    let endpoint = format!("{}/chat/completions", config.base_url.trim_end_matches('/'));

    let mut payload = json!({
        "model": config.model,
        "temperature": config.temperature,
        "max_tokens": config.max_tokens,
        "messages": [
            {
                "role": "system",
                "content": COPILOT_SYSTEM_PROMPT,
            },
            {
                "role": "user",
                "content": user_prompt,
            }
        ],
    });
    if !tools.is_empty() {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("tools".to_string(), Value::Array(tools.to_vec()));
            obj.insert("tool_choice".to_string(), Value::String("auto".to_string()));
        }
    }

    let body_bytes = serde_json::to_vec(&payload)
        .map_err(|err| format!("failed to serialize LLM chat request: {err}"))?;

    let auth_header = config
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| format!("Bearer {k}"));

    let mut headers: Vec<(&str, &str)> = vec![
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
    ];
    if let Some(ref auth_val) = auth_header {
        headers.push(("Authorization", auth_val.as_str()));
    }

    let resp = send_http_request(
        "POST",
        &endpoint,
        &headers,
        Some(body_bytes),
        DEFAULT_OUTBOUND_TIMEOUT,
    )
    .await?;

    if !(200..300).contains(&resp.status) {
        return Err(format!("LLM provider returned HTTP {}", resp.status));
    }

    let parsed: Value = serde_json::from_slice(&resp.body)
        .map_err(|err| format!("LLM provider returned invalid JSON: {err}"))?;
    parse_openai_chat_response(&parsed)
}

fn parse_openai_chat_response(parsed: &Value) -> Result<LlmChatOutcome, String> {
    let message = parsed
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .ok_or_else(|| "LLM response missing choices[0].message".to_string())?;

    // 1. Standard OpenAI `tool_calls` array
    if let Some(tool_calls) = message.get("tool_calls").and_then(Value::as_array) {
        if tool_calls.len() > 1 {
            return Ok(LlmChatOutcome::Replan);
        }
        if let Some(first_call) = tool_calls.first() {
            if let Some(function) = first_call.get("function") {
                let name = function
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "LLM tool_call missing function.name".to_string())?;
                let arguments = parse_tool_arguments(function.get("arguments"))?;
                return Ok(LlmChatOutcome::ToolCall {
                    name: name.to_string(),
                    arguments,
                });
            }
        }
    }

    // 2. Legacy OpenAI `function_call` object
    if let Some(function_call) = message.get("function_call").and_then(Value::as_object) {
        let name = function_call
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "LLM function_call missing name".to_string())?;
        let arguments = parse_tool_arguments(function_call.get("arguments"))?;
        return Ok(LlmChatOutcome::ToolCall {
            name: name.to_string(),
            arguments,
        });
    }

    // 3. Direct assistant text content (string or multimodal content-part array)
    if let Some(content) = message.get("content") {
        if let Some(text) = content.as_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Ok(LlmChatOutcome::Text(trimmed.to_string()));
            }
        } else if let Some(parts) = content.as_array() {
            let joined: Vec<&str> = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if !joined.is_empty() {
                return Ok(LlmChatOutcome::Text(joined.join("\n")));
            }
        }
    }

    Err("LLM response contained neither tool_calls nor text content".to_string())
}

fn parse_tool_arguments(raw: Option<&Value>) -> Result<Value, String> {
    match raw {
        None | Some(Value::Null) => Ok(json!({})),
        Some(Value::Object(map)) => Ok(Value::Object(map.clone())),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(json!({}));
            }
            let parsed: Value = serde_json::from_str(trimmed)
                .map_err(|err| format!("invalid JSON in LLM tool arguments: {err}"))?;
            if parsed.is_object() {
                Ok(parsed)
            } else {
                Err("LLM tool arguments must decode to a JSON object".to_string())
            }
        }
        Some(_) => Err("LLM tool arguments must be a JSON string or object".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn send_http_request_roundtrip_and_size_and_timeout_bounds(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let app = Router::new()
            .route(
                "/echo",
                post(|body: Bytes| async move { (axum::http::StatusCode::OK, body) }),
            )
            .route(
                "/oversize",
                get(|| async { vec![b'x'; MAX_OUTBOUND_RESPONSE_BYTES + 128] }),
            )
            .route(
                "/slow",
                get(|| async {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    "late"
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let ok_resp = send_http_request(
            "POST",
            &format!("http://{addr}/echo"),
            &[("Content-Type", "application/json")],
            Some(br#"{"hello":"workdeck"}"#.to_vec()),
            Duration::from_secs(3),
        )
        .await?;
        assert_eq!(ok_resp.status, 200);
        assert_eq!(ok_resp.body, br#"{"hello":"workdeck"}"#);

        let big_err = send_http_request(
            "GET",
            &format!("http://{addr}/oversize"),
            &[],
            None,
            Duration::from_secs(3),
        )
        .await;
        assert!(big_err.is_err());

        let timeout_err = send_http_request(
            "GET",
            &format!("http://{addr}/slow"),
            &[],
            None,
            Duration::from_millis(60),
        )
        .await;
        assert!(timeout_err.is_err());

        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn call_openai_compatible_chat_parses_text_and_tool_calls(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|Json(body): Json<Value>| async move {
                let prompt = body["messages"][1]["content"].as_str().unwrap_or("");
                if prompt.contains("restart") {
                    Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": null,
                                "tool_calls": [{
                                    "id": "call_1",
                                    "type": "function",
                                    "function": {
                                        "name": "panel__app__restart",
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
                                "content": "Workspace systems are nominal."
                            }
                        }]
                    }))
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let cfg = LlmProviderConfig {
            enabled: true,
            provider_name: "Mock Local".into(),
            base_url: format!("http://{addr}/v1"),
            model: "mock-1".into(),
            api_key: Some("ephemeral-key".into()),
            temperature: 0.2,
            max_tokens: 256,
        };

        let text_out = call_openai_compatible_chat(&cfg, "hello", &[]).await?;
        assert_eq!(
            text_out,
            LlmChatOutcome::Text("Workspace systems are nominal.".into())
        );

        let tool_out = call_openai_compatible_chat(&cfg, "please restart panel", &[]).await?;
        assert_eq!(
            tool_out,
            LlmChatOutcome::ToolCall {
                name: "panel__app__restart".into(),
                arguments: json!({ "panel_id": "panel-room-301" }),
            }
        );

        server.abort();
        Ok(())
    }
}
