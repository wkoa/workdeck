//! Workdeck Server: clean-room HTTP REST + WebSocket control plane for Agent-Native
//! office collaboration, wireless casting, multi-party WebRTC meetings, external MCP
//! tool exposure, and Android conference panel operations.

pub mod app;
pub mod auth;
pub mod mcp;
pub mod outbound;
pub mod realtime;
pub mod ws;

pub use app::{bind_and_prepare, build_router, serve, ServerConfig, ServerState};
pub use auth::{
    AuthFailure, AuthRateLimiter, AuthenticatedUser, OidcTransaction, PendingOidcStore,
    PendingTotpStore, PendingTotpVerify, DEFAULT_AUTH_RATE_LIMIT_MAX_REQUESTS,
    DEFAULT_AUTH_RATE_LIMIT_WINDOW_SECS, DEMO_USER_PASSWORD, MAX_AUTH_RATE_LIMIT_KEYS,
    OIDC_TX_COOKIE_NAME, SESSION_COOKIE_NAME, SESSION_TTL_SECS,
};
pub use mcp::build_mcp_server;
pub use outbound::{
    call_openai_compatible_chat, deliver_single_outgoing_webhook, dispatch_outgoing_webhooks,
    send_http_request, LlmChatOutcome, OutboundResponse, DEFAULT_OUTBOUND_TIMEOUT,
    MAX_OUTBOUND_RESPONSE_BYTES,
};
pub use realtime::{
    MeetingClientSignal, MeetingParticipant, MeetingSignalingHub, OnlineUserPresence,
    WorkspaceClientCommand, WorkspaceRealtimeHub, MAX_SDP_BYTES,
};
pub use ws::{validate_console_origin, ConsoleCommand, ConsoleOutbound, PanelWsHub};
