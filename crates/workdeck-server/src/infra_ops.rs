//! Live infrastructure probing, DNS provider synchronization (Cloudflare API, HMAC-signed
//! Webhook API, or local manual zone staging), and maintenance agent hook execution.

use std::time::{Duration, Instant};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpStream;
use workdeck_core::{
    hmac_sha256_hex, validate_llm_base_url, DnsProviderKind, DnsRecordSpec, DnsRecordType,
    ManagedDomain, ManagedServer, ServerHealthStatus,
};

use crate::outbound::{send_http_request, DEFAULT_OUTBOUND_TIMEOUT};

/// Default timeout applied to live server health probes (5 seconds).
pub const INFRA_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

const DEFAULT_CLOUDFLARE_API_BASE: &str = "https://api.cloudflare.com/client/v4";

/// Live health probe outcome returned by [`probe_managed_server`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProbeOutcome {
    /// Observed health classification (`healthy`, `degraded`, or `unreachable`).
    pub status: ServerHealthStatus,
    /// Round-trip probe latency in milliseconds.
    pub latency_ms: u64,
    /// Human-readable probe diagnostic summary.
    pub message: String,
}

/// Summary report returned by [`push_dns_records_to_provider`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsPushReport {
    /// DNS provider label (`"cloudflare"`, `"webhook_api"`, `"aliyun_dns"`, or `"manual"`).
    pub provider: String,
    /// Number of DNS records pushed remotely to the provider API.
    pub pushed_count: usize,
    /// `true` when records were pushed over the network to a configured DNS provider API.
    pub remote_synced: bool,
    /// Human-readable sync summary or copyable manual DNS zone instructions.
    pub message: String,
}

/// Executes a live bounded-timeout health probe against `server`.
///
/// - When `server.health_url` is set, performs an HTTP/HTTPS `GET` request (5s timeout) and
///   marks 2xx/3xx responses [`ServerHealthStatus::Healthy`] and 4xx/5xx responses
///   [`ServerHealthStatus::Degraded`].
/// - Otherwise performs a bounded TCP connect to `server.host:server.port` plus an optional
///   TLS handshake when `server.tls_enabled == true`.
pub async fn probe_managed_server(server: &ManagedServer) -> ServerProbeOutcome {
    let started = Instant::now();

    if let Some(url) = server
        .health_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Err(err) = validate_llm_base_url(url) {
            return ServerProbeOutcome {
                status: ServerHealthStatus::Unreachable,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!("Health URL rejected by safety policy: {err}"),
            };
        }

        return match send_http_request(
            "GET",
            url,
            &[("Accept", "application/json, text/plain, */*")],
            None,
            INFRA_PROBE_TIMEOUT,
        )
        .await
        {
            Ok(resp) if (200..400).contains(&resp.status) => ServerProbeOutcome {
                status: ServerHealthStatus::Healthy,
                latency_ms: resp.latency_ms,
                message: format!("HTTP {} OK from {url}", resp.status),
            },
            Ok(resp) => ServerProbeOutcome {
                status: ServerHealthStatus::Degraded,
                latency_ms: resp.latency_ms,
                message: format!("HTTP {} returned by health endpoint {url}", resp.status),
            },
            Err(err) => ServerProbeOutcome {
                status: ServerHealthStatus::Unreachable,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!("Health probe failed for {url}: {err}"),
            },
        };
    }

    let target = format!("{}:{}", server.host, server.port);
    let tcp_res = tokio::time::timeout(
        INFRA_PROBE_TIMEOUT,
        TcpStream::connect((server.host.as_str(), server.port)),
    )
    .await;

    let tcp = match tcp_res {
        Ok(Ok(stream)) => stream,
        Ok(Err(err)) => {
            return ServerProbeOutcome {
                status: ServerHealthStatus::Unreachable,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!("TCP connect failed for {target}: {err}"),
            };
        }
        Err(_) => {
            return ServerProbeOutcome {
                status: ServerHealthStatus::Unreachable,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!(
                    "TCP connect timed out after {} ms for {target}",
                    INFRA_PROBE_TIMEOUT.as_millis()
                ),
            };
        }
    };

    if server.tls_enabled {
        let native_tls = match native_tls::TlsConnector::new() {
            Ok(c) => c,
            Err(err) => {
                return ServerProbeOutcome {
                    status: ServerHealthStatus::Degraded,
                    latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    message: format!("TCP connected to {target}, TLS init error: {err}"),
                };
            }
        };
        let tls_connector = tokio_native_tls::TlsConnector::from(native_tls);
        match tokio::time::timeout(
            INFRA_PROBE_TIMEOUT,
            tls_connector.connect(&server.host, tcp),
        )
        .await
        {
            Ok(Ok(_tls_stream)) => ServerProbeOutcome {
                status: ServerHealthStatus::Healthy,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!("TCP+TLS handshake succeeded on {target}"),
            },
            Ok(Err(err)) => ServerProbeOutcome {
                status: ServerHealthStatus::Degraded,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!("TCP open on {target}, but TLS handshake failed: {err}"),
            },
            Err(_) => ServerProbeOutcome {
                status: ServerHealthStatus::Degraded,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                message: format!("TCP open on {target}, but TLS handshake timed out"),
            },
        }
    } else {
        ServerProbeOutcome {
            status: ServerHealthStatus::Healthy,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            message: format!("TCP connection succeeded on {target}"),
        }
    }
}

fn format_zone_instructions(domain: &ManagedDomain, records: &[DnsRecordSpec]) -> String {
    if records.is_empty() {
        return format!(
            "No missing DNS records required staging for '{}'.",
            domain.domain
        );
    }
    let lines: Vec<String> = records
        .iter()
        .map(|rec| {
            let rtype = dns_record_type_str(rec.record_type);
            let prio = rec.priority.map(|p| format!("{p} ")).unwrap_or_default();
            format!(
                "{} {} IN {} {}{}",
                rec.name, rec.ttl, rtype, prio, rec.value
            )
        })
        .collect();
    format!(
        "Records staged locally for '{}' (manual DNS sync). Copy into your DNS zone:\n{}",
        domain.domain,
        lines.join("\n")
    )
}

const fn dns_record_type_str(rtype: DnsRecordType) -> &'static str {
    match rtype {
        DnsRecordType::A => "A",
        DnsRecordType::Aaaa => "AAAA",
        DnsRecordType::Cname => "CNAME",
        DnsRecordType::Mx => "MX",
        DnsRecordType::Txt => "TXT",
    }
}

fn fqdn_for_record(domain: &str, name: &str) -> String {
    let clean_dom = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let clean_name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    if clean_name.is_empty() || clean_name == "@" || clean_name == clean_dom {
        clean_dom
    } else if clean_name.ends_with(&format!(".{clean_dom}")) {
        clean_name
    } else {
        format!("{clean_name}.{clean_dom}")
    }
}

/// Pushes reconciled DNS records for `domain` to the configured external DNS provider API
/// (`Cloudflare` or HMAC-SHA256-signed `WebhookApi`), or returns clean copyable local zone
/// instructions when `Manual` or unconfigured.
pub async fn push_dns_records_to_provider(
    domain: &ManagedDomain,
    records: &[DnsRecordSpec],
) -> Result<DnsPushReport, String> {
    match domain.dns_provider {
        DnsProviderKind::Cloudflare => {
            let token = domain
                .api_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let zone_id = domain
                .zone_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let (Some(api_token), Some(zone_id)) = (token, zone_id) else {
                return Ok(DnsPushReport {
                    provider: "cloudflare".into(),
                    pushed_count: 0,
                    remote_synced: false,
                    message: format_zone_instructions(domain, records),
                });
            };

            let base_url = domain
                .api_endpoint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_CLOUDFLARE_API_BASE);
            validate_llm_base_url(base_url)
                .map_err(|err| format!("Cloudflare API endpoint rejected: {err}"))?;

            let endpoint = format!(
                "{}/zones/{}/dns_records",
                base_url.trim_end_matches('/'),
                zone_id
            );
            let auth_header = format!("Bearer {api_token}");

            let mut pushed = 0usize;
            for rec in records {
                let mut payload = json!({
                    "type": dns_record_type_str(rec.record_type),
                    "name": fqdn_for_record(&domain.domain, &rec.name),
                    "content": rec.value,
                    "ttl": rec.ttl,
                });
                if let Some(priority) = rec.priority {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("priority".to_string(), json!(priority));
                    }
                }
                let body = serde_json::to_vec(&payload)
                    .map_err(|err| format!("failed to serialize Cloudflare DNS record: {err}"))?;
                let resp = send_http_request(
                    "POST",
                    &endpoint,
                    &[
                        ("Content-Type", "application/json"),
                        ("Accept", "application/json"),
                        ("Authorization", auth_header.as_str()),
                    ],
                    Some(body),
                    DEFAULT_OUTBOUND_TIMEOUT,
                )
                .await?;
                if !(200..300).contains(&resp.status) {
                    return Err(format!(
                        "Cloudflare DNS API returned HTTP {} while pushing {} {}",
                        resp.status,
                        dns_record_type_str(rec.record_type),
                        rec.name
                    ));
                }
                pushed += 1;
            }

            Ok(DnsPushReport {
                provider: "cloudflare".into(),
                pushed_count: pushed,
                remote_synced: true,
                message: format!(
                    "Synchronized {pushed} DNS record(s) for '{}' to Cloudflare zone '{zone_id}'.",
                    domain.domain
                ),
            })
        }
        DnsProviderKind::WebhookApi => {
            let Some(endpoint) = domain
                .api_endpoint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(DnsPushReport {
                    provider: "webhook_api".into(),
                    pushed_count: 0,
                    remote_synced: false,
                    message: format_zone_instructions(domain, records),
                });
            };

            validate_llm_base_url(endpoint)
                .map_err(|err| format!("DNS webhook endpoint rejected: {err}"))?;

            let payload = json!({
                "domain": domain.domain,
                "zone_id": domain.zone_id,
                "records": records,
            });
            let body = serde_json::to_vec(&payload)
                .map_err(|err| format!("failed to serialize DNS webhook payload: {err}"))?;

            let signing_key = domain.api_token.as_deref().unwrap_or("");
            let sig_hex = hmac_sha256_hex(signing_key.as_bytes(), &body);
            let sig_header = format!("sha256={sig_hex}");

            let resp = send_http_request(
                "POST",
                endpoint,
                &[
                    ("Content-Type", "application/json"),
                    ("Accept", "application/json"),
                    ("X-Workdeck-Event", "infra.dns.apply"),
                    ("X-Workdeck-Signature-256", sig_header.as_str()),
                ],
                Some(body),
                DEFAULT_OUTBOUND_TIMEOUT,
            )
            .await?;

            if !(200..300).contains(&resp.status) {
                return Err(format!(
                    "DNS webhook API returned HTTP {} for '{}'",
                    resp.status, domain.domain
                ));
            }

            Ok(DnsPushReport {
                provider: "webhook_api".into(),
                pushed_count: records.len(),
                remote_synced: true,
                message: format!(
                    "Pushed {} DNS record(s) for '{}' to signed DNS Webhook API (HTTP {}).",
                    records.len(),
                    domain.domain,
                    resp.status
                ),
            })
        }
        DnsProviderKind::AliyunDns => Ok(DnsPushReport {
            provider: "aliyun_dns".into(),
            pushed_count: 0,
            remote_synced: false,
            message: format_zone_instructions(domain, records),
        }),
        DnsProviderKind::Manual => Ok(DnsPushReport {
            provider: "manual".into(),
            pushed_count: 0,
            remote_synced: false,
            message: format_zone_instructions(domain, records),
        }),
    }
}

/// Triggers an HMAC-SHA256-signed maintenance webhook on `server` to restart `service`, or
/// returns a clear advisory message when no `agent_hook_url` is configured.
pub async fn trigger_server_service_hook(
    server: &ManagedServer,
    service: &str,
) -> Result<String, String> {
    let clean_service = service.trim().to_ascii_lowercase();
    let Some(hook_url) = server
        .agent_hook_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(format!(
            "Service restart for '{clean_service}' on '{}' was recorded in Cordon's audit trail. Configure agent_hook_url for automated remote execution, or restart '{clean_service}' manually via SSH.",
            server.name
        ));
    };

    validate_llm_base_url(hook_url)
        .map_err(|err| format!("server agent_hook_url rejected: {err}"))?;

    let payload = json!({
        "action": "restart_service",
        "service": clean_service,
        "server_id": server.id,
        "timestamp": Utc::now().to_rfc3339(),
    });
    let body = serde_json::to_vec(&payload)
        .map_err(|err| format!("failed to serialize service hook payload: {err}"))?;

    let secret = server.agent_hook_secret.as_deref().unwrap_or("");
    let sig_hex = hmac_sha256_hex(secret.as_bytes(), &body);
    let sig_header = format!("sha256={sig_hex}");

    let resp = send_http_request(
        "POST",
        hook_url,
        &[
            ("Content-Type", "application/json"),
            ("Accept", "application/json"),
            ("X-Workdeck-Event", "infra.server.restart_service"),
            ("X-Workdeck-Signature-256", sig_header.as_str()),
        ],
        Some(body),
        DEFAULT_OUTBOUND_TIMEOUT,
    )
    .await?;

    if !(200..300).contains(&resp.status) {
        return Err(format!(
            "maintenance agent hook on '{}' returned HTTP {} for service '{clean_service}'",
            server.name, resp.status
        ));
    }

    Ok(format!(
        "Signed maintenance hook executed restart of '{clean_service}' on '{}' (HTTP {}).",
        server.name, resp.status
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::body::Bytes;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::Value;
    use tokio::net::TcpListener;
    use workdeck_core::{verify_webhook_signature, ServerRole};

    use super::*;

    #[tokio::test]
    async fn probe_managed_server_checks_http_and_tcp() -> Result<(), Box<dyn std::error::Error>> {
        let app = Router::new()
            .route("/ok", get(|| async { (StatusCode::OK, "healthy") }))
            .route(
                "/warn",
                get(|| async { (StatusCode::SERVICE_UNAVAILABLE, "degraded") }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut srv = ManagedServer {
            id: "srv-test-1".into(),
            name: "Local Test Node".into(),
            role: ServerRole::WebProxy,
            host: "127.0.0.1".into(),
            port: addr.port(),
            health_url: Some(format!("http://{addr}/ok")),
            agent_hook_url: None,
            agent_hook_secret: None,
            tls_enabled: false,
            status: ServerHealthStatus::Unknown,
            last_checked_at: None,
            last_latency_ms: None,
            last_message: String::new(),
            notes: String::new(),
            created_at: Utc::now(),
        };

        let ok_probe = probe_managed_server(&srv).await;
        assert_eq!(ok_probe.status, ServerHealthStatus::Healthy);

        srv.health_url = Some(format!("http://{addr}/warn"));
        let deg_probe = probe_managed_server(&srv).await;
        assert_eq!(deg_probe.status, ServerHealthStatus::Degraded);

        // Plain TCP probe when health_url is None.
        srv.health_url = None;
        let tcp_probe = probe_managed_server(&srv).await;
        assert_eq!(tcp_probe.status, ServerHealthStatus::Healthy);

        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn push_dns_webhook_cloudflare_and_service_hook_sign_and_deliver(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let captured_webhook: Arc<Mutex<Option<(Value, bool)>>> = Arc::new(Mutex::new(None));
        let captured_cf: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let captured_hook: Arc<Mutex<Option<(Value, bool)>>> = Arc::new(Mutex::new(None));

        let wh_clone = Arc::clone(&captured_webhook);
        let cf_clone = Arc::clone(&captured_cf);
        let hk_clone = Arc::clone(&captured_hook);

        let app = Router::new()
            .route(
                "/dns-webhook",
                post(move |headers: HeaderMap, body: Bytes| {
                    let store = Arc::clone(&wh_clone);
                    async move {
                        let sig = headers
                            .get("x-workdeck-signature-256")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        let valid = verify_webhook_signature("dns-secret-123", &body, sig);
                        if let Ok(parsed) = serde_json::from_slice::<Value>(&body) {
                            if let Ok(mut guard) = store.lock() {
                                *guard = Some((parsed, valid));
                            }
                        }
                        (StatusCode::OK, Json(json!({ "ok": true })))
                    }
                }),
            )
            .route(
                "/client/v4/zones/zone-42/dns_records",
                post(move |headers: HeaderMap, Json(body): Json<Value>| {
                    let store = Arc::clone(&cf_clone);
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if auth != "Bearer cf-ephemeral-token" {
                            return (StatusCode::UNAUTHORIZED, Json(json!({ "success": false })));
                        }
                        if let Ok(mut guard) = store.lock() {
                            guard.push(body);
                        }
                        (StatusCode::OK, Json(json!({ "success": true })))
                    }
                }),
            )
            .route(
                "/server-hook",
                post(move |headers: HeaderMap, body: Bytes| {
                    let store = Arc::clone(&hk_clone);
                    async move {
                        let sig = headers
                            .get("x-workdeck-signature-256")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        let valid = verify_webhook_signature("hook-secret-456", &body, sig);
                        if let Ok(parsed) = serde_json::from_slice::<Value>(&body) {
                            if let Ok(mut guard) = store.lock() {
                                *guard = Some((parsed, valid));
                            }
                        }
                        (StatusCode::OK, Json(json!({ "restarted": true })))
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let rec = DnsRecordSpec {
            id: "dns-dmarc-1".into(),
            record_type: DnsRecordType::Txt,
            name: "_dmarc".into(),
            value: "v=DMARC1; p=quarantine".into(),
            ttl: 300,
            priority: None,
            managed_by_agent: true,
            verified: true,
        };

        // 1. WebhookApi push verifies HMAC-SHA256 signature
        let dom_wh = ManagedDomain {
            id: "dom-1".into(),
            domain: "example.com".into(),
            dns_provider: DnsProviderKind::WebhookApi,
            api_endpoint: Some(format!("http://{addr}/dns-webhook")),
            zone_id: Some("zone-42".into()),
            api_token: Some("dns-secret-123".into()),
            primary_host_ip: "198.51.100.10".into(),
            auto_tls: true,
            mail_enabled: true,
            dkim_selector: "workdeck1".into(),
            dkim_public_key_b64: "AAAA".into(),
            dkim_rotated_at: None,
            records: vec![rec.clone()],
            last_audit: None,
            created_at: Utc::now(),
        };
        let wh_report = push_dns_records_to_provider(&dom_wh, std::slice::from_ref(&rec)).await?;
        assert!(wh_report.remote_synced);
        assert_eq!(wh_report.pushed_count, 1);
        let (wh_payload, wh_sig_valid) = captured_webhook
            .lock()
            .map_err(|_| "lock poisoned")?
            .clone()
            .ok_or("missing webhook capture")?;
        assert!(wh_sig_valid);
        assert_eq!(wh_payload["domain"], "example.com");

        // 2. Cloudflare push sends Bearer token & FQDN
        let mut dom_cf = dom_wh.clone();
        dom_cf.dns_provider = DnsProviderKind::Cloudflare;
        dom_cf.api_endpoint = Some(format!("http://{addr}/client/v4"));
        dom_cf.api_token = Some("cf-ephemeral-token".into());
        let cf_report = push_dns_records_to_provider(&dom_cf, std::slice::from_ref(&rec)).await?;
        assert!(cf_report.remote_synced);
        assert_eq!(cf_report.pushed_count, 1);
        let cf_items = captured_cf.lock().map_err(|_| "lock poisoned")?.clone();
        assert_eq!(cf_items.len(), 1);
        assert_eq!(cf_items[0]["name"], "_dmarc.example.com");
        assert_eq!(cf_items[0]["type"], "TXT");

        // 3. Manual mode stages locally
        let mut dom_manual = dom_wh;
        dom_manual.dns_provider = DnsProviderKind::Manual;
        let manual_report = push_dns_records_to_provider(&dom_manual, &[rec]).await?;
        assert!(!manual_report.remote_synced);
        assert!(manual_report.message.contains("_dmarc"));

        // 4. Server service hook sends signed payload; without hook URL returns advisory note
        let mut srv = ManagedServer {
            id: "srv-1".into(),
            name: "Mail Node".into(),
            role: ServerRole::MailServer,
            host: "127.0.0.1".into(),
            port: addr.port(),
            health_url: None,
            agent_hook_url: Some(format!("http://{addr}/server-hook")),
            agent_hook_secret: Some("hook-secret-456".into()),
            tls_enabled: false,
            status: ServerHealthStatus::Healthy,
            last_checked_at: None,
            last_latency_ms: None,
            last_message: String::new(),
            notes: String::new(),
            created_at: Utc::now(),
        };
        let hook_msg = trigger_server_service_hook(&srv, "mox").await?;
        assert!(hook_msg.contains("mox"));
        let (hk_payload, hk_valid) = captured_hook
            .lock()
            .map_err(|_| "lock poisoned")?
            .clone()
            .ok_or("missing hook capture")?;
        assert!(hk_valid);
        assert_eq!(hk_payload["action"], "restart_service");
        assert_eq!(hk_payload["service"], "mox");

        srv.agent_hook_url = None;
        let advisory = trigger_server_service_hook(&srv, "mox").await?;
        assert!(advisory.contains("Cordon"));

        task.abort();
        Ok(())
    }
}
