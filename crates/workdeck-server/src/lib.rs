//! Workdeck Server: clean-room HTTP REST + WebSocket control plane for Agent-Native
//! workspace collaboration, wireless casting, and Android conference panel operations.

pub mod app;
pub mod ws;

pub use app::{bind_and_prepare, build_router, serve, ServerConfig, ServerState};
pub use ws::{validate_console_origin, ConsoleCommand, ConsoleOutbound, PanelWsHub};
