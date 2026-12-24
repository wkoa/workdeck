//! Pure-Rust bounded-timeout async RFC 5321 / RFC 5322 SMTP client supporting
//! `PlainLoopback`, `StartTls`, `ImplicitTls`, `AUTH PLAIN`, strict CRLF header-injection
//! guards, RFC 5321 dot-stuffing, and optional RFC 5545 `.ics` `multipart/mixed` invitations.

use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_native_tls::TlsStream;
use uuid::Uuid;
use workdeck_core::{validate_email_address, MailServerConfig, SmtpTlsMode};

/// Bounded per-step I/O timeout applied to every SMTP handshake, command, and read (10 seconds).
pub const SMTP_STEP_TIMEOUT: Duration = Duration::from_secs(10);

const MAX_SMTP_RESPONSE_LINES: usize = 64;
const MAX_SMTP_LINE_BYTES: usize = 8192;

/// Connectivity probe report returned by [`test_smtp_connection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpProbeReport {
    /// Whether TCP/TLS handshake, `EHLO`, and optional `AUTH PLAIN` succeeded.
    pub ok: bool,
    /// Greeting banner returned by the SMTP server (sanitized single/multi-line text).
    pub banner: String,
    /// Total probe round-trip latency in milliseconds.
    pub latency_ms: u64,
    /// Whether TLS encryption was active on the SMTP session (`StartTls` or `ImplicitTls`).
    pub tls_active: bool,
}

/// Outbound delivery result returned by [`send_smtp_email`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpSendResult {
    /// Final `250` acceptance response line returned after `DATA` completion.
    pub server_response: String,
    /// Total end-to-end delivery latency in milliseconds.
    pub latency_ms: u64,
}

enum SmtpTransport {
    Plain(BufReader<TcpStream>),
    Tls(Box<BufReader<TlsStream<TcpStream>>>),
}

impl SmtpTransport {
    async fn read_response(&mut self) -> Result<(u16, String), String> {
        tokio::time::timeout(SMTP_STEP_TIMEOUT, async {
            let mut lines = Vec::new();
            let mut final_code: Option<u16> = None;

            for _ in 0..MAX_SMTP_RESPONSE_LINES {
                let line = match self {
                    Self::Plain(r) => read_bounded_line(r, MAX_SMTP_LINE_BYTES).await?,
                    Self::Tls(r) => read_bounded_line(r.as_mut(), MAX_SMTP_LINE_BYTES).await?,
                };
                if line.len() < 3 {
                    return Err(format!("malformed short SMTP response line: '{line}'"));
                }
                let code: u16 = line[..3]
                    .parse()
                    .map_err(|_| format!("invalid SMTP status code in line: '{line}'"))?;
                final_code = Some(code);

                let text = if line.len() > 4 {
                    line[4..].trim().to_string()
                } else {
                    String::new()
                };
                if !text.is_empty() {
                    lines.push(text);
                }

                let continues = line.as_bytes().get(3) == Some(&b'-');
                if !continues {
                    return Ok((code, lines.join(" | ")));
                }
            }

            let code = final_code.unwrap_or(0);
            Err(format!(
                "SMTP server exceeded maximum multi-line response limit (last code {code})"
            ))
        })
        .await
        .map_err(|_| {
            format!(
                "SMTP read timed out after {} ms",
                SMTP_STEP_TIMEOUT.as_millis()
            )
        })?
    }

    async fn write_bytes(&mut self, data: &[u8]) -> Result<(), String> {
        tokio::time::timeout(SMTP_STEP_TIMEOUT, async {
            match self {
                Self::Plain(stream) => {
                    stream
                        .get_mut()
                        .write_all(data)
                        .await
                        .map_err(|err| format!("SMTP write failed: {err}"))?;
                    stream
                        .get_mut()
                        .flush()
                        .await
                        .map_err(|err| format!("SMTP flush failed: {err}"))
                }
                Self::Tls(stream) => {
                    stream
                        .get_mut()
                        .write_all(data)
                        .await
                        .map_err(|err| format!("SMTP TLS write failed: {err}"))?;
                    stream
                        .get_mut()
                        .flush()
                        .await
                        .map_err(|err| format!("SMTP TLS flush failed: {err}"))
                }
            }
        })
        .await
        .map_err(|_| {
            format!(
                "SMTP write timed out after {} ms",
                SMTP_STEP_TIMEOUT.as_millis()
            )
        })?
    }

    async fn send_command(&mut self, cmd: &str) -> Result<(u16, String), String> {
        let mut wire = String::with_capacity(cmd.len() + 2);
        wire.push_str(cmd);
        wire.push_str("\r\n");
        self.write_bytes(wire.as_bytes()).await?;
        self.read_response().await
    }

    async fn upgrade_starttls(self, host: &str) -> Result<Self, String> {
        let tcp = match self {
            Self::Plain(reader) => reader.into_inner(),
            Self::Tls(_) => return Err("SMTP connection is already using TLS".to_string()),
        };

        let native_tls_connector = native_tls::TlsConnector::new()
            .map_err(|err| format!("failed to initialize SMTP TLS connector: {err}"))?;
        let tls_connector = tokio_native_tls::TlsConnector::from(native_tls_connector);
        let tls_stream = tokio::time::timeout(SMTP_STEP_TIMEOUT, tls_connector.connect(host, tcp))
            .await
            .map_err(|_| {
                format!(
                    "SMTP STARTTLS handshake timed out after {} ms",
                    SMTP_STEP_TIMEOUT.as_millis()
                )
            })?
            .map_err(|err| format!("SMTP STARTTLS handshake failed: {err}"))?;

        Ok(Self::Tls(Box::new(BufReader::new(tls_stream))))
    }
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<String, String> {
    let mut buf = Vec::new();
    loop {
        let chunk = reader
            .fill_buf()
            .await
            .map_err(|err| format!("SMTP socket read error: {err}"))?;
        if chunk.is_empty() {
            if buf.is_empty() {
                return Err("SMTP server closed connection unexpectedly".to_string());
            }
            break;
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                return Err("SMTP response line exceeded maximum allowed length".to_string());
            }
            buf.extend_from_slice(&chunk[..take]);
            reader.consume(take);
            break;
        }
        let len = chunk.len();
        if buf.len().saturating_add(len) > max_bytes {
            return Err("SMTP response line exceeded maximum allowed length".to_string());
        }
        buf.extend_from_slice(chunk);
        reader.consume(len);
    }
    Ok(String::from_utf8_lossy(&buf)
        .trim_end_matches(['\r', '\n'])
        .to_string())
}

fn reject_header_control_chars(value: &str, label: &str) -> Result<(), String> {
    if value.contains('\r') || value.contains('\n') || value.contains('\0') {
        return Err(format!(
            "CRLF/NUL injection rejected in SMTP {label} header field"
        ));
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.trim().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

fn validate_transport_config(config: &MailServerConfig) -> Result<(String, u16, String), String> {
    reject_header_control_chars(&config.smtp_host, "smtp_host")?;
    reject_header_control_chars(&config.from_address, "from_address")?;
    reject_header_control_chars(&config.from_name, "from_name")?;
    reject_header_control_chars(&config.smtp_username, "smtp_username")?;
    if let Some(ref pw) = config.smtp_password {
        reject_header_control_chars(pw, "smtp_password")?;
    }

    let host = config.smtp_host.trim().to_string();
    if host.is_empty() {
        return Err("SMTP smtp_host must not be empty".to_string());
    }
    if config.smtp_port == 0 {
        return Err("SMTP smtp_port must be greater than 0".to_string());
    }
    if config.smtp_tls == SmtpTlsMode::PlainLoopback && !is_loopback_host(&host) {
        return Err(
            "PlainLoopback SMTP mode is strictly restricted to loopback hosts (127.0.0.1, localhost, ::1)"
                .to_string(),
        );
    }

    let clean_from = validate_email_address(&config.from_address)
        .map_err(|err| format!("invalid SMTP from_address: {err}"))?;
    Ok((host, config.smtp_port, clean_from))
}

fn ehlo_domain_for(config: &MailServerConfig) -> String {
    let raw = config.primary_domain.trim().trim_end_matches('.');
    if !raw.is_empty()
        && !raw.contains('\r')
        && !raw.contains('\n')
        && !raw.chars().any(char::is_whitespace)
    {
        raw.to_ascii_lowercase()
    } else {
        "localhost".to_string()
    }
}

async fn connect_and_authenticate(
    config: &MailServerConfig,
) -> Result<(SmtpTransport, String, bool, String), String> {
    let (host, port, clean_from) = validate_transport_config(config)?;
    let ehlo_domain = ehlo_domain_for(config);

    let tcp = tokio::time::timeout(SMTP_STEP_TIMEOUT, TcpStream::connect((host.as_str(), port)))
        .await
        .map_err(|_| {
            format!(
                "SMTP TCP connect to {host}:{port} timed out after {} ms",
                SMTP_STEP_TIMEOUT.as_millis()
            )
        })?
        .map_err(|err| format!("SMTP TCP connect to {host}:{port} failed: {err}"))?;

    let (mut transport, banner, tls_active) = match config.smtp_tls {
        SmtpTlsMode::ImplicitTls => {
            let native_tls_connector = native_tls::TlsConnector::new()
                .map_err(|err| format!("failed to initialize SMTP TLS connector: {err}"))?;
            let tls_connector = tokio_native_tls::TlsConnector::from(native_tls_connector);
            let tls_stream =
                tokio::time::timeout(SMTP_STEP_TIMEOUT, tls_connector.connect(&host, tcp))
                    .await
                    .map_err(|_| {
                        format!(
                            "SMTP ImplicitTls handshake timed out after {} ms",
                            SMTP_STEP_TIMEOUT.as_millis()
                        )
                    })?
                    .map_err(|err| format!("SMTP ImplicitTls handshake failed: {err}"))?;
            let mut tr = SmtpTransport::Tls(Box::new(BufReader::new(tls_stream)));
            let (code, banner) = tr.read_response().await?;
            if code != 220 {
                return Err(format!("SMTP server rejected connection with code {code}"));
            }
            let (ehlo_code, ehlo_msg) = tr.send_command(&format!("EHLO {ehlo_domain}")).await?;
            if ehlo_code != 250 {
                return Err(format!("SMTP EHLO failed ({ehlo_code}): {ehlo_msg}"));
            }
            (tr, banner, true)
        }
        SmtpTlsMode::StartTls => {
            let mut tr = SmtpTransport::Plain(BufReader::new(tcp));
            let (code, banner) = tr.read_response().await?;
            if code != 220 {
                return Err(format!("SMTP server rejected connection with code {code}"));
            }
            let (ehlo_code, ehlo_msg) = tr.send_command(&format!("EHLO {ehlo_domain}")).await?;
            if ehlo_code != 250 {
                return Err(format!("SMTP EHLO failed ({ehlo_code}): {ehlo_msg}"));
            }
            let (tls_code, tls_msg) = tr.send_command("STARTTLS").await?;
            if tls_code != 220 {
                return Err(format!("SMTP STARTTLS rejected ({tls_code}): {tls_msg}"));
            }
            tr = tr.upgrade_starttls(&host).await?;
            let (ehlo2_code, ehlo2_msg) = tr.send_command(&format!("EHLO {ehlo_domain}")).await?;
            if ehlo2_code != 250 {
                return Err(format!(
                    "SMTP post-STARTTLS EHLO failed ({ehlo2_code}): {ehlo2_msg}"
                ));
            }
            (tr, banner, true)
        }
        SmtpTlsMode::PlainLoopback => {
            let mut tr = SmtpTransport::Plain(BufReader::new(tcp));
            let (code, banner) = tr.read_response().await?;
            if code != 220 {
                return Err(format!("SMTP server rejected connection with code {code}"));
            }
            let (ehlo_code, ehlo_msg) = tr.send_command(&format!("EHLO {ehlo_domain}")).await?;
            if ehlo_code != 250 {
                return Err(format!("SMTP EHLO failed ({ehlo_code}): {ehlo_msg}"));
            }
            (tr, banner, false)
        }
    };

    // Optional AUTH PLAIN when both smtp_username and smtp_password are non-empty.
    let user = config.smtp_username.trim();
    if !user.is_empty() {
        if let Some(pass) = config.smtp_password.as_deref().filter(|p| !p.is_empty()) {
            let mut raw_auth = Vec::with_capacity(user.len() + pass.len() + 2);
            raw_auth.push(0u8);
            raw_auth.extend_from_slice(user.as_bytes());
            raw_auth.push(0u8);
            raw_auth.extend_from_slice(pass.as_bytes());
            let encoded = BASE64.encode(&raw_auth);

            let (auth_code, _auth_msg) = transport
                .send_command(&format!("AUTH PLAIN {encoded}"))
                .await?;
            if auth_code != 235 {
                return Err(format!(
                    "SMTP AUTH PLAIN failed with status code {auth_code}"
                ));
            }
        }
    }

    Ok((transport, banner, tls_active, clean_from))
}

/// Tests connectivity, TLS negotiation, `EHLO`, and optional `AUTH PLAIN` against the
/// configured SMTP server using strict bounded timeouts.
pub async fn test_smtp_connection(config: &MailServerConfig) -> Result<SmtpProbeReport, String> {
    let started = Instant::now();
    let (mut transport, banner, tls_active, _clean_from) = connect_and_authenticate(config).await?;
    let _ = transport.send_command("QUIT").await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    Ok(SmtpProbeReport {
        ok: true,
        banner,
        latency_ms,
        tls_active,
    })
}

/// Sends an RFC 5322 email (with optional RFC 5545 `.ics` `multipart/mixed` calendar invite)
/// over RFC 5321 SMTP with CRLF injection protection and RFC 5321 dot-stuffing.
pub async fn send_smtp_email(
    config: &MailServerConfig,
    to: &[String],
    subject: &str,
    body: &str,
    ics_content: Option<&str>,
) -> Result<SmtpSendResult, String> {
    if to.is_empty() {
        return Err("at least one recipient email address is required".to_string());
    }
    reject_header_control_chars(subject, "subject")?;

    let mut clean_recipients = Vec::with_capacity(to.len());
    for raw_rcpt in to {
        reject_header_control_chars(raw_rcpt, "recipient")?;
        let valid = validate_email_address(raw_rcpt)
            .map_err(|err| format!("invalid SMTP recipient '{raw_rcpt}': {err}"))?;
        clean_recipients.push(valid);
    }

    let started = Instant::now();
    let (mut transport, _banner, _tls_active, clean_from) =
        connect_and_authenticate(config).await?;

    let ehlo_domain = ehlo_domain_for(config);
    let raw_message = build_rfc5322_message(
        &config.from_name,
        &clean_from,
        &clean_recipients,
        subject,
        body,
        ics_content,
        &ehlo_domain,
    )?;
    let stuffed_wire = dot_stuff_smtp_data(&raw_message);

    let (mail_code, mail_msg) = transport
        .send_command(&format!("MAIL FROM:<{clean_from}>"))
        .await?;
    if !(200..300).contains(&mail_code) {
        return Err(format!("SMTP MAIL FROM rejected ({mail_code}): {mail_msg}"));
    }

    for rcpt in &clean_recipients {
        let (rcpt_code, rcpt_msg) = transport.send_command(&format!("RCPT TO:<{rcpt}>")).await?;
        if !(200..300).contains(&rcpt_code) {
            return Err(format!(
                "SMTP RCPT TO <{rcpt}> rejected ({rcpt_code}): {rcpt_msg}"
            ));
        }
    }

    let (data_code, data_msg) = transport.send_command("DATA").await?;
    if data_code != 354 {
        return Err(format!("SMTP DATA rejected ({data_code}): {data_msg}"));
    }

    transport.write_bytes(stuffed_wire.as_bytes()).await?;
    let (done_code, done_msg) = transport.read_response().await?;
    if !(200..300).contains(&done_code) {
        return Err(format!(
            "SMTP message body rejected ({done_code}): {done_msg}"
        ));
    }

    let _ = transport.send_command("QUIT").await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    Ok(SmtpSendResult {
        server_response: format!("{done_code} {done_msg}").trim().to_string(),
        latency_ms,
    })
}

fn normalize_crlf(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            other => out.push(other),
        }
    }
    out
}

/// Applies RFC 5321 section 4.5.2 dot-stuffing (`\r\n.` -> `\r\n..`, plus leading `.` on line 1)
/// and appends the terminating `\r\n.\r\n` sequence.
pub fn dot_stuff_smtp_data(message_crlf: &str) -> String {
    let normalized = normalize_crlf(message_crlf);
    let mut out = String::with_capacity(normalized.len() + 32);
    for (idx, line) in normalized.split("\r\n").enumerate() {
        if idx > 0 {
            out.push_str("\r\n");
        }
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
    }
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    out
}

fn format_from_header(from_name: &str, from_addr: &str) -> String {
    let trimmed = from_name.trim();
    if trimmed.is_empty() {
        format!("<{from_addr}>")
    } else {
        let escaped = trimmed.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\" <{from_addr}>")
    }
}

fn build_rfc5322_message(
    from_name: &str,
    from_addr: &str,
    recipients: &[String],
    subject: &str,
    body: &str,
    ics_content: Option<&str>,
    msg_domain: &str,
) -> Result<String, String> {
    reject_header_control_chars(from_name, "from_name")?;
    reject_header_control_chars(from_addr, "from_address")?;
    reject_header_control_chars(subject, "subject")?;

    let date_header = Utc::now().to_rfc2822();
    let message_id = format!("<{}@{}>", Uuid::new_v4().simple(), msg_domain);
    let from_header = format_from_header(from_name, from_addr);
    let to_header = recipients.join(", ");
    let clean_subject = subject.trim();
    let normalized_body = normalize_crlf(body);

    let mut msg = String::new();
    msg.push_str(&format!("From: {from_header}\r\n"));
    msg.push_str(&format!("To: {to_header}\r\n"));
    msg.push_str(&format!("Subject: {clean_subject}\r\n"));
    msg.push_str(&format!("Date: {date_header}\r\n"));
    msg.push_str(&format!("Message-ID: {message_id}\r\n"));
    msg.push_str("MIME-Version: 1.0\r\n");

    if let Some(ics) = ics_content.map(str::trim).filter(|s| !s.is_empty()) {
        let boundary = format!("workdeck-mime-{}", Uuid::new_v4().simple());
        let normalized_ics = normalize_crlf(ics);
        msg.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
        ));
        msg.push_str(&format!("--{boundary}\r\n"));
        msg.push_str("Content-Type: text/plain; charset=utf-8\r\n");
        msg.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
        msg.push_str(&normalized_body);
        if !normalized_body.ends_with("\r\n") {
            msg.push_str("\r\n");
        }
        msg.push_str(&format!("--{boundary}\r\n"));
        msg.push_str(
            "Content-Type: text/calendar; charset=utf-8; method=REQUEST; name=\"invite.ics\"\r\n",
        );
        msg.push_str("Content-Disposition: attachment; filename=\"invite.ics\"\r\n");
        msg.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
        msg.push_str(&normalized_ics);
        if !normalized_ics.ends_with("\r\n") {
            msg.push_str("\r\n");
        }
        msg.push_str(&format!("--{boundary}--\r\n"));
    } else {
        msg.push_str("Content-Type: text/plain; charset=utf-8\r\n");
        msg.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
        msg.push_str(&normalized_body);
    }

    Ok(msg)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use workdeck_core::MailServerMode;

    use super::*;

    #[derive(Debug, Default, Clone)]
    struct MockSmtpCapture {
        commands: Vec<String>,
        data_raw: String,
    }

    async fn spawn_mock_smtp_server() -> Result<
        (
            u16,
            Arc<Mutex<MockSmtpCapture>>,
            tokio::task::JoinHandle<()>,
        ),
        Box<dyn std::error::Error>,
    > {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let capture = Arc::new(Mutex::new(MockSmtpCapture::default()));
        let cap_clone = Arc::clone(&capture);

        let handle = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let cap = Arc::clone(&cap_clone);
                tokio::spawn(async move {
                    let (reader_half, mut writer) = stream.into_split();
                    let mut reader = BufReader::new(reader_half);
                    let _ = writer
                        .write_all(b"220 mock.example.com ESMTP WorkdeckTest\r\n")
                        .await;

                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line).await {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                        if let Ok(mut guard) = cap.lock() {
                            guard.commands.push(trimmed.clone());
                        }
                        let upper = trimmed.to_ascii_uppercase();
                        if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                            let _ = writer
                                .write_all(b"250-mock.example.com\r\n250 AUTH PLAIN\r\n")
                                .await;
                        } else if upper.starts_with("AUTH PLAIN ") {
                            let expected = BASE64.encode(b"\0mailer@example.com\0test-pass-123");
                            if trimmed.strip_prefix("AUTH PLAIN ") == Some(expected.as_str()) {
                                let _ =
                                    writer.write_all(b"235 Authentication successful\r\n").await;
                            } else {
                                let _ = writer.write_all(b"535 Invalid credentials\r\n").await;
                            }
                        } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") {
                            let _ = writer.write_all(b"250 OK\r\n").await;
                        } else if upper == "DATA" {
                            let _ = writer
                                .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                                .await;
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
                            if let Ok(mut guard) = cap.lock() {
                                guard.data_raw = data_buf;
                            }
                            let _ = writer.write_all(b"250 Queued as mock-msg-1\r\n").await;
                        } else if upper == "QUIT" {
                            let _ = writer.write_all(b"221 Bye\r\n").await;
                            break;
                        } else {
                            let _ = writer.write_all(b"500 Unknown command\r\n").await;
                        }
                    }
                });
            }
        });

        Ok((port, capture, handle))
    }

    #[tokio::test]
    async fn smtp_probe_and_send_with_auth_plain_dot_stuffing_and_ics(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (port, capture, server_task) = spawn_mock_smtp_server().await?;

        let cfg = MailServerConfig {
            mode: MailServerMode::ExternalSmtp,
            primary_domain: "example.com".into(),
            from_address: "noreply@example.com".into(),
            from_name: "Workdeck Mail".into(),
            smtp_host: "127.0.0.1".into(),
            smtp_port: port,
            smtp_tls: SmtpTlsMode::PlainLoopback,
            smtp_username: "mailer@example.com".into(),
            smtp_password: Some("test-pass-123".into()),
            ..MailServerConfig::default()
        };

        // 1. Connectivity probe succeeds with banner and AUTH PLAIN.
        let probe = test_smtp_connection(&cfg).await?;
        assert!(probe.ok);
        assert!(probe.banner.contains("WorkdeckTest"));
        assert!(!probe.tls_active);

        // 2. Full email send with dot-stuffed line and .ics attachment.
        let body = "Hello team,\n.leading-dot-must-be-stuffed\nRegards";
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nSUMMARY:Sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let send_res = send_smtp_email(
            &cfg,
            &["external@example.org".into()],
            "Quarterly Review",
            body,
            Some(ics),
        )
        .await?;
        assert!(send_res.server_response.contains("250"));

        let captured = capture
            .lock()
            .map_err(|_| "mock capture lock poisoned")?
            .clone();
        assert!(captured.commands.iter().any(|c| c == "EHLO example.com"));
        assert!(captured
            .commands
            .iter()
            .any(|c| c.starts_with("AUTH PLAIN ")));
        assert!(captured
            .commands
            .iter()
            .any(|c| c == "MAIL FROM:<noreply@example.com>"));
        assert!(captured
            .commands
            .iter()
            .any(|c| c == "RCPT TO:<external@example.org>"));
        assert!(captured.commands.iter().any(|c| c == "DATA"));
        // Verify RFC 5321 dot-stuffing on the wire!
        assert!(captured
            .data_raw
            .contains("\r\n..leading-dot-must-be-stuffed\r\n"));
        // Verify multipart/mixed with text/calendar invite.ics!
        assert!(captured.data_raw.contains("Content-Type: multipart/mixed;"));
        assert!(captured.data_raw.contains("Content-Type: text/calendar;"));
        assert!(captured.data_raw.contains("BEGIN:VCALENDAR"));

        // 3. CRLF header injection guard rejects injected headers before touching socket.
        let inj_subject = send_smtp_email(
            &cfg,
            &["external@example.org".into()],
            "Hello\r\nBcc: attacker@example.net",
            "body",
            None,
        )
        .await;
        assert!(inj_subject.is_err());

        let inj_rcpt = send_smtp_email(
            &cfg,
            &["user@example.org\r\nRCPT TO:<evil@example.net>".into()],
            "Normal Subject",
            "body",
            None,
        )
        .await;
        assert!(inj_rcpt.is_err());

        let mut inj_from_cfg = cfg.clone();
        inj_from_cfg.from_address = "sender@example.com\nX-Injected: yes".into();
        let inj_from = send_smtp_email(
            &inj_from_cfg,
            &["external@example.org".into()],
            "Normal Subject",
            "body",
            None,
        )
        .await;
        assert!(inj_from.is_err());

        // 4. PlainLoopback strictly rejects non-loopback hosts.
        let mut bad_loopback = cfg;
        bad_loopback.smtp_host = "mail.example.com".into();
        let bad_res = test_smtp_connection(&bad_loopback).await;
        assert!(bad_res.is_err());

        server_task.abort();
        Ok(())
    }
}
