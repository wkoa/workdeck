//! Workdeck Server: clean-room HTTP REST + WebSocket control plane for Agent-Native
//! office collaboration, enterprise webmail, Shared Team Drive, wireless casting,
//! multi-party WebRTC meetings, external MCP tool exposure, in-app infrastructure ops,
//! and Android conference panel operations.

pub mod app;
pub mod auth;
pub mod infra_ops;
pub mod mcp;
pub mod outbound;
pub mod realtime;
pub mod smtp;
pub mod ws;

pub use app::{bind_and_prepare, build_router, serve, ServerConfig, ServerState};
pub use auth::{
    AuthFailure, AuthRateLimiter, AuthenticatedUser, EmailCodePurpose, EmailCodeVerifyOutcome,
    OidcTransaction, PendingEmailCodeStore, PendingOidcStore, PendingTotpStore, PendingTotpVerify,
    UserSessionRegistry, DEFAULT_AUTH_RATE_LIMIT_MAX_REQUESTS, DEFAULT_AUTH_RATE_LIMIT_WINDOW_SECS,
    DEMO_USER_PASSWORD, MAX_AUTH_RATE_LIMIT_KEYS, MAX_EMAIL_CODE_ATTEMPTS,
    MAX_PENDING_EMAIL_CODE_ENTRIES, OIDC_TX_COOKIE_NAME, PENDING_EMAIL_CODE_TTL_SECS,
    SESSION_COOKIE_NAME, SESSION_TTL_SECS,
};
pub use infra_ops::{
    probe_managed_server, push_dns_records_to_provider, trigger_server_service_hook, DnsPushReport,
    ServerProbeOutcome, INFRA_PROBE_TIMEOUT,
};
pub use mcp::build_mcp_server;
pub use outbound::{
    call_openai_compatible_chat, deliver_single_outgoing_webhook, dispatch_outgoing_webhooks,
    resolve_and_pin_socket_addr, send_http_request, send_http_request_stream, LlmChatOutcome,
    OutboundResponse, OutboundStreamResponse, DEFAULT_OUTBOUND_TIMEOUT,
    MAX_OUTBOUND_RESPONSE_BYTES, MAX_OUTBOUND_STREAM_BYTES,
};
pub use realtime::{
    MeetingClientSignal, MeetingParticipant, MeetingSignalingHub, OnlineUserPresence,
    WorkspaceClientCommand, WorkspaceRealtimeHub, MAX_SDP_BYTES,
};
pub use smtp::{
    dot_stuff_smtp_data, send_smtp_email, test_smtp_connection, SmtpProbeReport, SmtpSendResult,
    SMTP_STEP_TIMEOUT,
};
pub use ws::{validate_console_origin, ConsoleCommand, ConsoleOutbound, PanelWsHub};
