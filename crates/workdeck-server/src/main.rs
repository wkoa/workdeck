//! Workdeck HTTP + WebSocket server CLI entrypoint.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use workdeck_server::app::{serve, ServerConfig};

/// Workdeck Agent-Native office workspace, wireless casting, and Android conference panel server.
#[derive(Debug, Parser)]
#[command(name = "workdeck-server", version, about)]
struct Cli {
    /// Socket address to listen on.
    #[arg(long, default_value = "127.0.0.1:8787")]
    bind: SocketAddr,

    /// Directory containing the Web Console static files (`index.html`, `styles.css`, `app.js`).
    #[arg(long, default_value = "web")]
    web_dir: PathBuf,

    /// Seed RFC 5737/2606 demo workspace data and enable the in-process `panel-room-301` simulator.
    #[arg(long, default_value_t = false)]
    demo: bool,

    /// Optional persistent directory for full workspace state, attachments, audit trails, and SOP checkpoints.
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Additional trusted browser `Origin` headers allowed on WebSocket endpoints (repeatable).
    #[arg(long = "allowed-origin")]
    allowed_origins: Vec<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let config = ServerConfig {
        bind_addr: cli.bind,
        web_dir: cli.web_dir,
        demo: cli.demo,
        data_dir: cli.data_dir,
        allowed_origins: cli.allowed_origins,
    };

    if let Err(err) = serve(config).await {
        eprintln!("workdeck-server failed: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
