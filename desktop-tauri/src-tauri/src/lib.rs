//! Workdeck Tauri 2 native desktop shell (`MIT OR Apache-2.0`).
//!
//! Provides:
//! - Safe server URL validation (`https://` or loopback `http://127.0.0.1` / `localhost` / `[::1]`)
//! - Bundled `workdeck-server` sidecar discovery, lifecycle management, and `/api/health` readiness probe
//! - Pure-std remote server TCP reachability probe
//! - Persistent multi-profile server configuration (`profiles.json`)
//! - Native LocalSend v2 LAN Drop streaming receiver (`ferry-lan` / `ferry-proto`)
//! - Cryptographic Ed25519 signed desktop release manifest verification (`weir-manifest`)
//! - Attended Remote Assistance capability reporting & invite validation (`telepane-desktop`)
//! - Native system tray menu (`Open Personal Assistant (#today)`, `Open Settings Center (#settings)`,
//!   `Open Workspace`, `Return to Launcher`, `Stop Local Server`, `Quit Workdeck`)
//! - Persisted non-sensitive launcher preferences (`launcher_prefs.json`)

pub mod lan_drop;
pub mod remote_assist;
pub mod updater;

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, ToSocketAddrs};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow};
use url::{Host, Url};
use zeroize::Zeroizing;

/// Application version synchronized with Cargo package version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const MENU_OPEN_PERSONAL_ASSISTANT: &str = "open_personal_assistant";
const MENU_OPEN_SETTINGS_CENTER: &str = "open_settings_center";
const MENU_OPEN_WORKSPACE: &str = "open_workspace";
const MENU_RETURN_TO_LAUNCHER: &str = "return_to_launcher";
const MENU_STOP_LOCAL_SERVER: &str = "stop_local_server";
const MENU_QUIT: &str = "quit_workdeck";
const MAIN_WINDOW_LABEL: &str = "main";
const PROFILES_FILENAME: &str = "profiles.json";
const LAUNCHER_PREFS_FILENAME: &str = "launcher_prefs.json";
const LOCAL_SERVER_STATUS_EVENT: &str = "local-server-status";
const LOCAL_WORKSPACE_DIR_NAME: &str = "workspace-data";
const LOCAL_AUTHORITY_DIR_NAME: &str = "authority-anchor";
const LAN_DROP_DIR_NAME: &str = "lan-drop";
const HEALTH_POLL_TIMEOUT: Duration = Duration::from_secs(12);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(120);
const REMOTE_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const DEFAULT_OMLX_PORT: u16 = 8000;
const OMLX_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OMLX_SETTINGS_BYTES: u64 = 1024 * 1024;
const MAX_OMLX_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_OMLX_MODELS: usize = 128;
const PERSONAL_TODAY_FRAGMENT: &str = "today";
const SETTINGS_FRAGMENT: &str = "settings";
const MAX_PROFILE_NAME_CHARS: usize = 80;

/// Target triple recorded at compile time by `build.rs`.
const COMPILED_TARGET_TRIPLE: Option<&str> = option_env!("WORKDECK_TARGET_TRIPLE");

/// Saved team server connection profile persisted to `profiles.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServerProfile {
    /// Stable profile identifier.
    pub id: String,
    /// User-friendly profile name.
    pub name: String,
    /// Validated server URL (`https://...` or loopback `http://...`).
    pub url: String,
    /// Last update timestamp (Unix seconds).
    pub updated_at_epoch_secs: u64,
}

/// Snapshot of the managed local `workdeck-server` child process.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalServerStatus {
    /// Whether the managed sidecar process is currently running.
    pub running: bool,
    /// Loopback URL (`http://127.0.0.1:<port>`) when running.
    pub url: Option<String>,
    /// Bound TCP port when running.
    pub port: Option<u16>,
    /// Whether running in ephemeral `--demo` sandbox mode.
    pub demo: bool,
    /// Persistent workspace data directory when running in persistent mode.
    pub data_dir: Option<String>,
    /// Physically detached anti-rollback authority anchor directory when running in persistent mode.
    #[serde(default)]
    pub authority_dir: Option<String>,
}

/// Non-sensitive desktop launcher preferences persisted in `launcher_prefs.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LauncherPrefs {
    /// Automatically navigate to `/#today` Personal Assistant when starting the local server.
    #[serde(default)]
    pub auto_open_today: bool,
}

/// Initial state payload returned to the zero-build launcher UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherInfo {
    /// Workdeck Desktop semantic version.
    pub app_version: String,
    /// Whether a runnable `workdeck-server` binary was discovered.
    pub sidecar_available: bool,
    /// Discovered path to `workdeck-server`, if found.
    pub sidecar_path: Option<String>,
    /// Current managed local sidecar status.
    pub local_server: LocalServerStatus,
    /// Saved remote/local server profiles.
    pub profiles: Vec<ServerProfile>,
    /// Persisted desktop launcher preferences (`launcher_prefs.json`).
    #[serde(default)]
    pub launcher_prefs: LauncherPrefs,
    /// Suggested OS app data directory path used for persistent local server mode.
    pub data_dir_hint: Option<String>,
    /// Suggested sibling OS directory path used for the detached anti-rollback authority anchor.
    #[serde(default)]
    pub authority_dir_hint: Option<String>,
    /// Target CPU architecture label (`aarch64`, `x86_64`, etc.) for release verification defaults.
    pub target_arch: String,
    /// Attended Remote Assistance (Telepane) capabilities on the current host OS.
    pub remote_assist: remote_assist::RemoteAssistCapabilities,
}

/// Result of probing a remote or loopback server endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteProbeResult {
    /// Whether a TCP connection succeeded within the timeout.
    pub reachable: bool,
    /// Normalized validated URL.
    pub normalized_url: String,
    /// URL scheme (`https` or `http`).
    pub scheme: String,
    /// Target host name or IP literal.
    pub host: String,
    /// Effective TCP port.
    pub port: u16,
    /// Measured TCP connect latency in milliseconds.
    pub latency_ms: u64,
    /// Whether `/api/health` returned HTTP 200 OK (checked for loopback HTTP endpoints).
    pub health_ok: bool,
}

/// Result of probing a local loopback oMLX OpenAI-compatible inference server (`127.0.0.1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OmlxProbeResult {
    /// Whether `127.0.0.1:<port>` answered `GET /v1/models` with HTTP 200 OK.
    pub reachable: bool,
    /// Loopback base URL (`http://127.0.0.1:<port>`).
    pub base_url: String,
    /// Discovered model IDs parsed from OpenAI-compatible `{"data":[{"id":"..."}]}`.
    pub models: Vec<String>,
    /// Whether `~/.omlx/settings.json` was found on disk.
    pub settings_file_found: bool,
    /// Measured probe latency in milliseconds.
    pub latency_ms: u64,
    /// Optional sanitized error message (never includes secrets or raw auth headers).
    pub error: Option<String>,
}

/// Managed lifecycle state for the bundled local `workdeck-server` child process.
#[derive(Debug, Default)]
pub struct LocalServerManager {
    child: Option<Child>,
    port: Option<u16>,
    demo: bool,
    data_dir: Option<PathBuf>,
    authority_dir: Option<PathBuf>,
    binary_path: Option<PathBuf>,
}

impl LocalServerManager {
    /// Starts `workdeck-server` on an ephemeral `127.0.0.1` port and waits for `/api/health`.
    pub fn start(
        &mut self,
        binary: PathBuf,
        demo: bool,
        data_dir: Option<PathBuf>,
        authority_dir: Option<PathBuf>,
        web_dir: Option<PathBuf>,
    ) -> Result<LocalServerStatus, String> {
        self.stop();

        let port = allocate_loopback_port()?;
        let (effective_data_dir, effective_authority_dir) = if demo {
            (None, None)
        } else {
            if let Some(ref dir) = data_dir {
                fs::create_dir_all(dir)
                    .map_err(|err| format!("failed to create workspace data directory: {err}"))?;
            }
            if let Some(ref auth_dir) = authority_dir {
                prepare_detached_authority_dir(auth_dir, data_dir.as_deref())?;
            }
            (data_dir, authority_dir)
        };

        let mut cmd = Command::new(&binary);
        cmd.arg("--bind").arg(format!("127.0.0.1:{port}"));
        if demo {
            cmd.arg("--demo");
        } else {
            if let Some(ref dir) = effective_data_dir {
                cmd.arg("--data-dir").arg(dir);
            }
            if let Some(ref auth_dir) = effective_authority_dir {
                cmd.arg("--authority-dir").arg(auth_dir);
            }
        }
        if let Some(ref web) = web_dir {
            cmd.arg("--web-dir").arg(web);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|err| {
            format!(
                "failed to launch workdeck-server at {}: {err}",
                binary.display()
            )
        })?;

        if let Err(err) = wait_for_local_health(port, &mut child, HEALTH_POLL_TIMEOUT) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }

        self.child = Some(child);
        self.port = Some(port);
        self.demo = demo;
        self.data_dir = effective_data_dir;
        self.authority_dir = effective_authority_dir;
        self.binary_path = Some(binary);

        Ok(self.status())
    }

    /// Terminates the running local server child process, if any.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.port = None;
        self.demo = false;
        self.data_dir = None;
        self.authority_dir = None;
        self.binary_path = None;
    }

    /// Returns the live status of the local server, cleaning up if the child exited.
    pub fn status(&mut self) -> LocalServerStatus {
        let mut exited = false;
        if let Some(ref mut child) = self.child {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => exited = true,
                Ok(None) => {}
            }
        }
        if exited {
            self.child = None;
            self.port = None;
            self.demo = false;
            self.data_dir = None;
            self.authority_dir = None;
            self.binary_path = None;
        }

        match (self.child.is_some(), self.port) {
            (true, Some(port)) => LocalServerStatus {
                running: true,
                url: Some(format!("http://127.0.0.1:{port}")),
                port: Some(port),
                demo: self.demo,
                data_dir: self
                    .data_dir
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                authority_dir: self
                    .authority_dir
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
            },
            _ => LocalServerStatus::default(),
        }
    }
}

impl Drop for LocalServerManager {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Shared Tauri application state.
#[derive(Debug)]
pub struct AppState {
    local_server: Arc<Mutex<LocalServerManager>>,
    lan_drop: Arc<tokio::sync::Mutex<lan_drop::DesktopLanDropManager>>,
    launcher_url: Mutex<Option<Url>>,
}

impl AppState {
    fn new() -> Self {
        Self {
            local_server: Arc::new(Mutex::new(LocalServerManager::default())),
            lan_drop: Arc::new(tokio::sync::Mutex::new(
                lan_drop::DesktopLanDropManager::default(),
            )),
            launcher_url: Mutex::new(None),
        }
    }

    fn set_launcher_url(&self, url: Url) {
        if let Ok(mut guard) = self.launcher_url.lock() {
            *guard = Some(url);
        }
    }

    fn launcher_url(&self) -> Option<Url> {
        self.launcher_url
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .or_else(default_launcher_url)
    }

    fn stop_managed_local_server_only(&self) -> Option<u16> {
        if let Ok(mut guard) = self.local_server.lock() {
            let previous_port = guard.status().port;
            guard.stop();
            return previous_port;
        }
        None
    }

    fn stop_local_server(&self) {
        if let Ok(mut guard) = self.local_server.lock() {
            guard.stop();
        }
        if let Ok(mut guard) = self.lan_drop.try_lock() {
            guard.stop();
        }
    }
}

fn default_launcher_url() -> Option<Url> {
    #[cfg(target_os = "windows")]
    let raw = "http://tauri.localhost/";
    #[cfg(not(target_os = "windows"))]
    let raw = "tauri://localhost/";
    Url::parse(raw).ok()
}

/// Validates a Workdeck server URL.
///
/// Permits ONLY:
/// - `https://` URLs with a non-empty host
/// - `http://` URLs strictly targeting loopback (`127.0.0.1`, `localhost`, or `[::1]`)
///
/// Rejects `javascript:`, `file:`, `data:`, embedded userinfo credentials, and cleartext
/// non-loopback `http://` URLs.
pub fn validate_server_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("server URL must not be empty".to_string());
    }

    let mut parsed = Url::parse(trimmed).map_err(|err| format!("invalid server URL: {err}"))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("server URL must not contain embedded credentials".to_string());
    }

    match parsed.scheme() {
        "https" => {
            if parsed.host().is_none() {
                return Err("https server URL must include a host".to_string());
            }
        }
        "http" => {
            let is_loopback = match parsed.host() {
                Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            };
            if !is_loopback {
                return Err(
                    "remote servers must use https://; plain http:// is only allowed for 127.0.0.1, ::1, or localhost"
                        .to_string(),
                );
            }
        }
        other => {
            return Err(format!(
                "unsupported URL scheme '{other}'; only https:// or loopback http:// is allowed"
            ));
        }
    }

    parsed.set_fragment(None);
    Ok(parsed)
}

/// Validates a workspace URL and optionally attaches a strictly validated route fragment
/// (for example `"today"` -> `<url>/#today`).
pub fn build_workspace_url_with_fragment(raw: &str, fragment: Option<&str>) -> Result<Url, String> {
    let mut parsed = validate_server_url(raw)?;
    if let Some(raw_frag) = fragment {
        let cleaned = raw_frag.trim().trim_start_matches('#');
        if !cleaned.is_empty() {
            if cleaned.len() > 64
                || !cleaned
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/'))
            {
                return Err("workspace route fragment contains invalid characters".to_string());
            }
            parsed.set_fragment(Some(cleaned));
        }
    }
    Ok(parsed)
}

/// Builds a validated direct URL to the Personal & OPC Daily Assistant view (`#today`).
pub fn build_personal_workspace_url(raw: &str) -> Result<Url, String> {
    build_workspace_url_with_fragment(raw, Some(PERSONAL_TODAY_FRAGMENT))
}

/// Builds a validated direct URL to the Settings Center view (`#settings`).
pub fn build_settings_workspace_url(raw: &str) -> Result<Url, String> {
    build_workspace_url_with_fragment(raw, Some(SETTINGS_FRAGMENT))
}

/// Resolves the destination URL for a tray navigation action.
///
/// When `local_server_url` is `Some`, navigates the active local server to the optional
/// route fragment (`#today`, `#settings`, or `/` when `None`). When `local_server_url` is
/// `None`, falls back to `launcher_url` if `open_launcher_when_stopped` is `true`.
pub fn resolve_tray_target_url(
    local_server_url: Option<&str>,
    launcher_url: Option<&Url>,
    fragment: Option<&str>,
    open_launcher_when_stopped: bool,
) -> Option<Url> {
    match local_server_url {
        Some(raw) => build_workspace_url_with_fragment(raw, fragment)
            .ok()
            .or_else(|| launcher_url.cloned()),
        None if open_launcher_when_stopped => launcher_url.cloned(),
        None => None,
    }
}

/// Returns `true` when `url` targets the loopback `127.0.0.1` server on `port`.
pub fn url_matches_loopback_port(url: &Url, port: u16) -> bool {
    let is_loopback_host = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    url.scheme() == "http" && is_loopback_host && url.port_or_known_default() == Some(port)
}

/// Resolves the persistent local workspace data directory under `app_data_dir`.
pub fn persistent_data_dir_from_base(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(LOCAL_WORKSPACE_DIR_NAME)
}

/// Resolves the physically detached anti-rollback authority-anchor directory as a sibling
/// next to `workspace-data` under `app_data_dir` (never nested inside `workspace-data`).
pub fn persistent_authority_dir_from_base(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(LOCAL_AUTHORITY_DIR_NAME)
}

/// Validates sibling separation, creates the detached authority-anchor directory, and sets
/// restrictive `0700` permissions on Unix.
pub fn prepare_detached_authority_dir(
    authority_dir: &Path,
    data_dir: Option<&Path>,
) -> Result<(), String> {
    if authority_dir.as_os_str().is_empty() {
        return Err("authority directory path must not be empty".to_string());
    }
    if authority_dir.to_string_lossy().contains('\0') {
        return Err("authority directory path must not contain NUL bytes".to_string());
    }
    if let Some(workspace) = data_dir {
        if authority_dir == workspace
            || authority_dir.starts_with(workspace)
            || workspace.starts_with(authority_dir)
        {
            return Err(
                "authority-anchor directory must be a physically separate sibling of workspace-data"
                    .to_string(),
            );
        }
    }
    if let Ok(meta) = fs::symlink_metadata(authority_dir) {
        if meta.file_type().is_symlink() {
            return Err("authority-anchor directory must not be a symbolic link".to_string());
        }
        if !meta.file_type().is_dir() {
            return Err("authority-anchor path exists and is not a directory".to_string());
        }
    }
    fs::create_dir_all(authority_dir)
        .map_err(|err| format!("failed to create authority-anchor directory: {err}"))?;

    #[cfg(unix)]
    {
        fs::set_permissions(authority_dir, fs::Permissions::from_mode(0o700))
            .map_err(|err| format!("failed to set 0700 permissions on authority-anchor: {err}"))?;
    }

    if let Some(workspace) = data_dir {
        if workspace.exists() {
            let canon_auth = fs::canonicalize(authority_dir)
                .map_err(|err| format!("failed to resolve authority-anchor directory: {err}"))?;
            let canon_workspace = fs::canonicalize(workspace)
                .map_err(|err| format!("failed to resolve workspace data directory: {err}"))?;
            if canon_auth == canon_workspace
                || canon_auth.starts_with(&canon_workspace)
                || canon_workspace.starts_with(&canon_auth)
            {
                return Err(
                    "authority-anchor directory must not resolve inside or overlap workspace-data"
                        .to_string(),
                );
            }
        }
    }

    Ok(())
}

fn server_executable_names(target_triple: Option<&str>) -> Vec<String> {
    let suffix = std::env::consts::EXE_SUFFIX;
    let mut names = vec![format!("workdeck-server{suffix}")];
    if let Some(triple) = target_triple {
        if !triple.is_empty() {
            names.push(format!("workdeck-server-{triple}{suffix}"));
        }
    }
    names
}

fn find_server_in_dir(dir: &Path, target_triple: Option<&str>) -> Option<PathBuf> {
    for name in server_executable_names(target_triple) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Deterministic helper for sidecar binary resolution across explicit directories and a `PATH` value.
pub fn resolve_server_binary_in_dirs(
    exe_dir: Option<&Path>,
    search_dirs: &[PathBuf],
    path_env: Option<&OsStr>,
    target_triple: Option<&str>,
) -> Option<PathBuf> {
    if let Some(dir) = exe_dir {
        if let Some(found) = find_server_in_dir(dir, target_triple) {
            return Some(found);
        }
        let binaries_sub = dir.join("binaries");
        if let Some(found) = find_server_in_dir(&binaries_sub, target_triple) {
            return Some(found);
        }
    }

    for dir in search_dirs {
        if let Some(found) = find_server_in_dir(dir, target_triple) {
            return Some(found);
        }
    }

    if let Some(raw_path) = path_env {
        for dir in std::env::split_paths(raw_path) {
            if let Some(found) = find_server_in_dir(&dir, target_triple) {
                return Some(found);
            }
        }
    }

    None
}

/// Resolves the `workdeck-server` sidecar executable across bundled Tauri locations,
/// local monorepo build outputs (`../../target/{release,debug}`), and system `PATH`.
pub fn resolve_server_binary(exe_dir: Option<&Path>) -> Option<PathBuf> {
    let mut search_dirs = Vec::new();

    // Tauri crate local binaries directory & workspace target directories (for `cargo tauri dev`)
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    search_dirs.push(manifest_dir.join("binaries"));
    if let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) {
        search_dirs.push(repo_root.join("target").join("release"));
        search_dirs.push(repo_root.join("target").join("debug"));
    }

    if let Ok(cwd) = std::env::current_dir() {
        search_dirs.push(cwd.join("target").join("release"));
        search_dirs.push(cwd.join("target").join("debug"));
        if let Some(parent) = cwd.parent() {
            search_dirs.push(parent.join("target").join("release"));
            search_dirs.push(parent.join("target").join("debug"));
        }
    }

    let path_env = std::env::var_os("PATH");
    resolve_server_binary_in_dirs(
        exe_dir,
        &search_dirs,
        path_env.as_deref(),
        COMPILED_TARGET_TRIPLE,
    )
}

fn resolve_web_dir(resource_dir: Option<&Path>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(res) = resource_dir {
        candidates.push(res.join("web"));
    }
    if let Some(exe) = exe_dir {
        candidates.push(exe.join("web"));
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) {
        candidates.push(repo_root.join("web"));
    }

    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("web"));
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.join("web"));
        }
    }

    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

fn allocate_loopback_port() -> Result<u16, String> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
        .map_err(|err| format!("failed to allocate loopback port: {err}"))?;
    let addr = listener
        .local_addr()
        .map_err(|err| format!("failed to read allocated loopback port: {err}"))?;
    Ok(addr.port())
}

/// Issues a raw HTTP/1.1 `GET /api/health` request over loopback TCP with short timeouts.
fn http_health_check_loopback(port: u16) -> bool {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    let req = b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    if stream.write_all(req).is_err() {
        return false;
    }

    let mut buf = [0u8; 4096];
    let mut total = 0usize;
    while total < buf.len() {
        match stream.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(_) => break,
        }
    }
    if total == 0 {
        return false;
    }

    let text = String::from_utf8_lossy(&buf[..total]);
    let status_ok = text
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("HTTP/1.") && line.contains(" 200 "));
    status_ok && (text.contains("\"ok\"") || text.contains("workdeck-server"))
}

fn wait_for_local_health(port: u16, child: &mut Child, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(format!(
                    "workdeck-server exited before becoming healthy (status: {status})"
                ));
            }
            Ok(None) => {}
            Err(err) => {
                return Err(format!("failed to monitor workdeck-server process: {err}"));
            }
        }

        if http_health_check_loopback(port) {
            return Ok(());
        }
        thread::sleep(HEALTH_POLL_INTERVAL);
    }

    Err(format!(
        "timed out waiting for local workdeck-server on 127.0.0.1:{port} to answer /api/health"
    ))
}

/// Validates and probes TCP reachability for a remote or loopback Workdeck server URL.
pub fn probe_server_blocking(raw_url: &str) -> Result<RemoteProbeResult, String> {
    let parsed = validate_server_url(raw_url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "server URL is missing a host".to_string())?
        .to_string();
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| "server URL has no resolvable port".to_string())?;

    let target = format!("{host}:{port}");
    let addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .map_err(|err| format!("DNS resolution failed for {host}: {err}"))?
        .collect();

    if addrs.is_empty() {
        return Err(format!("no network addresses resolved for {host}"));
    }

    let started = Instant::now();
    let mut last_err = String::from("connection refused");
    let mut connected = false;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, REMOTE_PROBE_TIMEOUT) {
            Ok(_stream) => {
                connected = true;
                break;
            }
            Err(err) => {
                last_err = err.to_string();
            }
        }
    }

    if !connected {
        return Err(format!("could not connect to {host}:{port} ({last_err})"));
    }

    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let health_ok = parsed.scheme() == "http" && http_health_check_loopback(port);

    Ok(RemoteProbeResult {
        reachable: true,
        normalized_url: normalize_profile_url(&parsed),
        scheme: parsed.scheme().to_string(),
        host,
        port,
        latency_ms,
        health_ok,
    })
}

fn default_omlx_settings_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");

    home.map(|dir| PathBuf::from(dir).join(".omlx").join("settings.json"))
}

/// Reads optional `auth.api_key` from `~/.omlx/settings.json` strictly in memory via `Zeroizing`.
/// Never logs or exposes the key or raw file contents.
fn read_omlx_settings_key(path: Option<&Path>) -> (bool, Option<Zeroizing<String>>) {
    #[derive(Deserialize)]
    struct OmlxSettings {
        auth: Option<OmlxAuth>,
    }
    #[derive(Deserialize)]
    struct OmlxAuth {
        api_key: Option<String>,
    }

    let Some(path) = path else {
        return (false, None);
    };
    let Ok(meta) = fs::metadata(path) else {
        return (false, None);
    };
    if !meta.is_file() {
        return (false, None);
    }
    if meta.len() > MAX_OMLX_SETTINGS_BYTES {
        return (true, None);
    }
    let Ok(raw_bytes) = fs::read(path) else {
        return (true, None);
    };
    let raw = Zeroizing::new(raw_bytes);
    let Ok(parsed) = serde_json::from_slice::<OmlxSettings>(&raw) else {
        return (true, None);
    };
    let Some(api_key) = parsed.auth.and_then(|a| a.api_key) else {
        return (true, None);
    };
    let key = Zeroizing::new(api_key);
    if key.trim().is_empty() || key.len() > 4096 || key.chars().any(char::is_control) {
        return (true, None);
    }
    (true, Some(key))
}

fn split_http_head_and_body(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((&raw[..pos], &raw[pos + 4..]));
    }
    if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
        return Some((&raw[..pos], &raw[pos + 2..]));
    }
    None
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor < raw.len() {
        let Some(line_rel_end) = raw[cursor..].iter().position(|&b| b == b'\n') else {
            return Err("truncated chunked HTTP response".to_string());
        };
        let line_bytes = &raw[cursor..cursor + line_rel_end];
        let line_str = std::str::from_utf8(line_bytes)
            .map_err(|_| "invalid UTF-8 in chunk size header".to_string())?;
        let size_hex = line_str
            .trim_end_matches('\r')
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| "invalid HTTP chunk size".to_string())?;
        cursor += line_rel_end + 1;
        if chunk_size == 0 {
            return Ok(out);
        }
        if out.len().saturating_add(chunk_size) > MAX_OMLX_RESPONSE_BYTES {
            return Err("oMLX response exceeded maximum size".to_string());
        }
        if cursor.saturating_add(chunk_size) > raw.len() {
            return Err("truncated chunk payload".to_string());
        }
        out.extend_from_slice(&raw[cursor..cursor + chunk_size]);
        cursor += chunk_size;
        if raw.get(cursor) == Some(&b'\r') {
            cursor += 1;
        }
        if raw.get(cursor) == Some(&b'\n') {
            cursor += 1;
        }
    }
    Ok(out)
}

fn parse_omlx_models_json(body: &[u8]) -> Result<Vec<String>, String> {
    #[derive(Deserialize)]
    struct ModelsResponse {
        data: Vec<ModelEntry>,
    }
    #[derive(Deserialize)]
    struct ModelEntry {
        id: String,
    }

    let parsed: ModelsResponse = serde_json::from_slice(body)
        .map_err(|_| "unexpected JSON format from /v1/models".to_string())?;
    let mut models = Vec::new();
    for entry in parsed.data {
        let id = entry.id.trim();
        if id.is_empty() || id.chars().any(char::is_control) {
            continue;
        }
        if !models.iter().any(|existing: &String| existing == id) {
            models.push(id.to_string());
            if models.len() >= MAX_OMLX_MODELS {
                break;
            }
        }
    }
    Ok(models)
}

fn probe_local_omlx_with_settings(port: u16, settings_path: Option<&Path>) -> OmlxProbeResult {
    let base_url = format!("http://127.0.0.1:{port}");
    let (settings_file_found, api_key) = read_omlx_settings_key(settings_path);
    if port == 0 {
        return OmlxProbeResult {
            reachable: false,
            base_url,
            models: Vec::new(),
            settings_file_found,
            latency_ms: 0,
            error: Some("oMLX port must be between 1 and 65535".to_string()),
        };
    }

    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let started = Instant::now();
    let deadline = started + OMLX_PROBE_TIMEOUT;
    let elapsed_ms = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    let mut stream = match TcpStream::connect_timeout(&addr, OMLX_PROBE_TIMEOUT) {
        Ok(s) => s,
        Err(err) => {
            return OmlxProbeResult {
                reachable: false,
                base_url,
                models: Vec::new(),
                settings_file_found,
                latency_ms: elapsed_ms(),
                error: Some(format!("127.0.0.1:{port} unreachable ({err})")),
            };
        }
    };

    let _ = stream.set_read_timeout(Some(OMLX_PROBE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(OMLX_PROBE_TIMEOUT));

    let mut req = Zeroizing::new(Vec::with_capacity(256));
    req.extend_from_slice(
        format!(
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\nConnection: close\r\n"
        )
        .as_bytes(),
    );
    if let Some(ref key) = api_key {
        req.extend_from_slice(b"Authorization: Bearer ");
        req.extend_from_slice(key.as_bytes());
        req.extend_from_slice(b"\r\n");
    }
    req.extend_from_slice(b"\r\n");

    if let Err(err) = stream.write_all(&req) {
        return OmlxProbeResult {
            reachable: false,
            base_url,
            models: Vec::new(),
            settings_file_found,
            latency_ms: elapsed_ms(),
            error: Some(format!("failed to send /v1/models request: {err}")),
        };
    }
    drop(req);

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    while raw.len() < MAX_OMLX_RESPONSE_BYTES {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let _ = stream.set_read_timeout(Some(remaining));
        let max_read = (MAX_OMLX_RESPONSE_BYTES - raw.len()).min(chunk.len());
        match stream.read(&mut chunk[..max_read]) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if raw.is_empty() {
                    return OmlxProbeResult {
                        reachable: false,
                        base_url,
                        models: Vec::new(),
                        settings_file_found,
                        latency_ms: elapsed_ms(),
                        error: Some("timed out waiting for /v1/models response".to_string()),
                    };
                }
                break;
            }
            Err(err) => {
                return OmlxProbeResult {
                    reachable: false,
                    base_url,
                    models: Vec::new(),
                    settings_file_found,
                    latency_ms: elapsed_ms(),
                    error: Some(format!("failed to read /v1/models response: {err}")),
                };
            }
        }
    }

    let Some((head_bytes, body_bytes)) = split_http_head_and_body(&raw) else {
        return OmlxProbeResult {
            reachable: false,
            base_url,
            models: Vec::new(),
            settings_file_found,
            latency_ms: elapsed_ms(),
            error: Some("invalid HTTP response from local oMLX endpoint".to_string()),
        };
    };

    let head_text = String::from_utf8_lossy(head_bytes);
    let mut lines = head_text.lines();
    let status_code = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok());

    let Some(status) = status_code else {
        return OmlxProbeResult {
            reachable: false,
            base_url,
            models: Vec::new(),
            settings_file_found,
            latency_ms: elapsed_ms(),
            error: Some("malformed HTTP status line from local oMLX endpoint".to_string()),
        };
    };

    if status != 200 {
        let msg = if status == 401 || status == 403 {
            format!("oMLX returned HTTP {status} (authentication required; check ~/.omlx/settings.json)")
        } else {
            format!("oMLX returned HTTP {status}")
        };
        return OmlxProbeResult {
            reachable: false,
            base_url,
            models: Vec::new(),
            settings_file_found,
            latency_ms: elapsed_ms(),
            error: Some(msg),
        };
    }

    let is_chunked = lines.any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });

    let decoded_body = if is_chunked {
        match decode_chunked_body(body_bytes) {
            Ok(bytes) => bytes,
            Err(err) => {
                return OmlxProbeResult {
                    reachable: false,
                    base_url,
                    models: Vec::new(),
                    settings_file_found,
                    latency_ms: elapsed_ms(),
                    error: Some(err),
                };
            }
        }
    } else {
        body_bytes.to_vec()
    };

    match parse_omlx_models_json(&decoded_body) {
        Ok(models) => OmlxProbeResult {
            reachable: true,
            base_url,
            models,
            settings_file_found,
            latency_ms: elapsed_ms(),
            error: None,
        },
        Err(err) => OmlxProbeResult {
            reachable: false,
            base_url,
            models: Vec::new(),
            settings_file_found,
            latency_ms: elapsed_ms(),
            error: Some(err),
        },
    }
}

/// Probes a local loopback oMLX server strictly on `127.0.0.1:<port>` (`GET /v1/models`, 2s timeout).
///
/// If `~/.omlx/settings.json` exists, reads `auth.api_key` strictly in memory via `Zeroizing`
/// to authenticate the loopback probe without ever logging or returning the key.
pub fn probe_local_omlx_blocking(port: u16) -> OmlxProbeResult {
    probe_local_omlx_with_settings(port, default_omlx_settings_path().as_deref())
}

fn normalize_profile_url(parsed: &Url) -> String {
    let raw = parsed.as_str();
    if parsed.path() == "/" && parsed.query().is_none() {
        raw.trim_end_matches('/').to_string()
    } else {
        raw.to_string()
    }
}

fn fnv1a_64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

fn write_json_atomic<T: Serialize + ?Sized>(
    path: &Path,
    value: &T,
    label: &str,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create config directory: {err}"))?;
    }

    let payload = serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to serialize {label}: {err}"))?;
    let bytes = format!("{payload}\n");

    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        "{}.tmp.{}.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config"),
        std::process::id(),
        seq
    );
    let tmp_path = path.with_file_name(tmp_name);
    if let Err(err) = fs::write(&tmp_path, &bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to write temporary {label} file: {err}"));
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        #[cfg(windows)]
        {
            if fs::write(path, &bytes).is_ok() {
                let _ = fs::remove_file(&tmp_path);
                return Ok(());
            }
        }
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to atomically replace {label}: {err}"));
    }

    Ok(())
}

/// Loads persisted launcher preferences from `path`, falling back to defaults if missing or invalid.
pub fn load_launcher_prefs(path: &Path) -> LauncherPrefs {
    if !path.is_file() {
        return LauncherPrefs::default();
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return LauncherPrefs::default();
    };
    if raw.trim().is_empty() {
        return LauncherPrefs::default();
    }
    serde_json::from_str::<LauncherPrefs>(&raw).unwrap_or_default()
}

/// Atomically persists non-sensitive launcher preferences (`launcher_prefs.json`).
pub fn save_launcher_prefs(path: &Path, prefs: &LauncherPrefs) -> Result<(), String> {
    write_json_atomic(path, prefs, "launcher preferences")
}

/// Loads saved server profiles from a JSON file, returning an empty list if none exists yet.
pub fn load_profiles(path: &Path) -> Result<Vec<ServerProfile>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw =
        fs::read_to_string(path).map_err(|err| format!("failed to read server profiles: {err}"))?;
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str::<Vec<ServerProfile>>(&raw)
        .map_err(|err| format!("invalid server profiles JSON: {err}"))
}

/// Validates and saves (or updates) a server profile inside `path`, returning the updated list.
pub fn save_profile(path: &Path, name: &str, raw_url: &str) -> Result<Vec<ServerProfile>, String> {
    let parsed = validate_server_url(raw_url)?;
    let normalized_url = normalize_profile_url(&parsed);

    let trimmed_name = name.trim();
    let final_name: String = if trimmed_name.is_empty() {
        parsed
            .host_str()
            .unwrap_or("Workdeck Server")
            .chars()
            .take(MAX_PROFILE_NAME_CHARS)
            .collect()
    } else {
        trimmed_name.chars().take(MAX_PROFILE_NAME_CHARS).collect()
    };

    let mut profiles = load_profiles(path).unwrap_or_default();
    let now = now_epoch_secs();

    if let Some(existing) = profiles.iter_mut().find(|p| p.url == normalized_url) {
        existing.name = final_name;
        existing.updated_at_epoch_secs = now;
    } else {
        profiles.push(ServerProfile {
            id: format!("srv-{}", fnv1a_64_hex(&normalized_url)),
            name: final_name,
            url: normalized_url,
            updated_at_epoch_secs: now,
        });
    }

    profiles.sort_by(|a, b| {
        b.updated_at_epoch_secs
            .cmp(&a.updated_at_epoch_secs)
            .then_with(|| a.name.cmp(&b.name))
    });

    write_json_atomic(path, &profiles, "server profiles")?;
    Ok(profiles)
}

/// Deletes a server profile by `id` from `path` and returns the remaining profiles.
pub fn delete_profile(path: &Path, id: &str) -> Result<Vec<ServerProfile>, String> {
    let mut profiles = load_profiles(path)?;
    profiles.retain(|p| p.id != id);
    write_json_atomic(path, &profiles, "server profiles")?;
    Ok(profiles)
}

fn config_file_path_for(app: &AppHandle, filename: &str) -> Result<PathBuf, String> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("failed to resolve app config directory: {err}"))?;
    Ok(config_dir.join(filename))
}

fn profiles_path_for(app: &AppHandle) -> Result<PathBuf, String> {
    config_file_path_for(app, PROFILES_FILENAME)
}

fn launcher_prefs_path_for(app: &AppHandle) -> Result<PathBuf, String> {
    config_file_path_for(app, LAUNCHER_PREFS_FILENAME)
}

fn persistent_data_dir_for(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| persistent_data_dir_from_base(&dir))
}

fn persistent_authority_dir_for(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| persistent_authority_dir_from_base(&dir))
}

#[tauri::command]
fn get_launcher_info(app: AppHandle, state: State<'_, AppState>) -> Result<LauncherInfo, String> {
    let exe_dir = current_exe_dir();
    let sidecar = resolve_server_binary(exe_dir.as_deref());
    let local_server = state
        .local_server
        .lock()
        .map_err(|_| "local server state lock poisoned".to_string())?
        .status();

    let profiles = profiles_path_for(&app)
        .and_then(|path| load_profiles(&path))
        .unwrap_or_default();
    let launcher_prefs = launcher_prefs_path_for(&app)
        .map(|path| load_launcher_prefs(&path))
        .unwrap_or_default();

    let data_dir_hint = persistent_data_dir_for(&app).map(|dir| dir.to_string_lossy().into_owned());
    let authority_dir_hint =
        persistent_authority_dir_for(&app).map(|dir| dir.to_string_lossy().into_owned());

    Ok(LauncherInfo {
        app_version: APP_VERSION.to_string(),
        sidecar_available: sidecar.is_some(),
        sidecar_path: sidecar.map(|p| p.to_string_lossy().into_owned()),
        local_server,
        profiles,
        launcher_prefs,
        data_dir_hint,
        authority_dir_hint,
        target_arch: updater::current_target_arch().to_string(),
        remote_assist: remote_assist::remote_assist_capabilities(),
    })
}

#[tauri::command]
fn get_launcher_prefs(app: AppHandle) -> Result<LauncherPrefs, String> {
    let path = launcher_prefs_path_for(&app)?;
    Ok(load_launcher_prefs(&path))
}

#[tauri::command]
fn set_launcher_prefs(app: AppHandle, prefs: LauncherPrefs) -> Result<LauncherPrefs, String> {
    let path = launcher_prefs_path_for(&app)?;
    save_launcher_prefs(&path, &prefs)?;
    Ok(prefs)
}

#[tauri::command]
async fn start_local_server(
    app: AppHandle,
    state: State<'_, AppState>,
    demo: bool,
) -> Result<LocalServerStatus, String> {
    let exe_dir = current_exe_dir();
    let binary = resolve_server_binary(exe_dir.as_deref()).ok_or_else(|| {
        "workdeck-server sidecar binary was not found next to the desktop app or in PATH"
            .to_string()
    })?;

    let (data_dir, authority_dir) = if demo {
        (None, None)
    } else {
        let data = persistent_data_dir_for(&app)
            .ok_or_else(|| "failed to resolve OS app data directory".to_string())?;
        let authority = persistent_authority_dir_for(&app)
            .ok_or_else(|| "failed to resolve OS authority-anchor directory".to_string())?;
        (Some(data), Some(authority))
    };

    let resource_dir = app.path().resource_dir().ok();
    let web_dir = resolve_web_dir(resource_dir.as_deref(), exe_dir.as_deref());
    let manager = Arc::clone(&state.local_server);

    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = manager
            .lock()
            .map_err(|_| "local server state lock poisoned".to_string())?;
        guard.start(binary, demo, data_dir, authority_dir, web_dir)
    })
    .await
    .map_err(|err| format!("local server start task failed: {err}"))?
}

#[tauri::command]
fn stop_local_server(state: State<'_, AppState>) -> Result<LocalServerStatus, String> {
    let mut guard = state
        .local_server
        .lock()
        .map_err(|_| "local server state lock poisoned".to_string())?;
    guard.stop();
    Ok(guard.status())
}

#[tauri::command]
fn get_local_server_status(state: State<'_, AppState>) -> Result<LocalServerStatus, String> {
    let mut guard = state
        .local_server
        .lock()
        .map_err(|_| "local server state lock poisoned".to_string())?;
    Ok(guard.status())
}

#[tauri::command]
async fn probe_remote_server(url: String) -> Result<RemoteProbeResult, String> {
    tauri::async_runtime::spawn_blocking(move || probe_server_blocking(&url))
        .await
        .map_err(|err| format!("remote server probe task failed: {err}"))?
}

#[tauri::command]
async fn probe_local_omlx(port: Option<u16>) -> Result<OmlxProbeResult, String> {
    let target_port = port.unwrap_or(DEFAULT_OMLX_PORT);
    tauri::async_runtime::spawn_blocking(move || probe_local_omlx_blocking(target_port))
        .await
        .map_err(|err| format!("local oMLX probe task failed: {err}"))
}

#[tauri::command]
fn list_server_profiles(app: AppHandle) -> Result<Vec<ServerProfile>, String> {
    let path = profiles_path_for(&app)?;
    load_profiles(&path)
}

#[tauri::command]
fn save_server_profile(
    app: AppHandle,
    name: String,
    url: String,
) -> Result<Vec<ServerProfile>, String> {
    let path = profiles_path_for(&app)?;
    save_profile(&path, &name, &url)
}

#[tauri::command]
fn delete_server_profile(app: AppHandle, id: String) -> Result<Vec<ServerProfile>, String> {
    let path = profiles_path_for(&app)?;
    delete_profile(&path, &id)
}

#[tauri::command]
fn open_workspace_url(
    window: WebviewWindow,
    url: String,
    fragment: Option<String>,
) -> Result<(), String> {
    let parsed = build_workspace_url_with_fragment(&url, fragment.as_deref())?;
    window
        .navigate(parsed)
        .map_err(|err| format!("failed to navigate to workspace URL: {err}"))?;
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
fn open_personal_workspace(
    window: WebviewWindow,
    state: State<'_, AppState>,
    url: Option<String>,
) -> Result<(), String> {
    let target_raw = match url.filter(|s| !s.trim().is_empty()) {
        Some(raw) => raw,
        None => {
            let mut guard = state
                .local_server
                .lock()
                .map_err(|_| "local server state lock poisoned".to_string())?;
            guard
                .status()
                .url
                .ok_or_else(|| "local server is not running".to_string())?
        }
    };
    let parsed = build_personal_workspace_url(&target_raw)?;
    window
        .navigate(parsed)
        .map_err(|err| format!("failed to navigate to personal workspace: {err}"))?;
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
fn return_to_launcher(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    let launcher_url = state
        .launcher_url()
        .ok_or_else(|| "launcher URL is unavailable".to_string())?;
    window
        .navigate(launcher_url)
        .map_err(|err| format!("failed to return to launcher: {err}"))?;
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
async fn get_lan_drop_status(
    state: State<'_, AppState>,
) -> Result<lan_drop::LanDropStatus, String> {
    let guard = state.lan_drop.lock().await;
    Ok(guard.status())
}

#[tauri::command]
async fn start_lan_drop_receiver(
    app: AppHandle,
    state: State<'_, AppState>,
    alias: Option<String>,
    pin: Option<String>,
    bind_addr: Option<String>,
) -> Result<lan_drop::LanDropStatus, String> {
    let receive_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("failed to resolve app data dir: {err}"))?
        .join(LAN_DROP_DIR_NAME);
    let device_alias = alias
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Workdeck Desktop".to_string());
    let bind = bind_addr
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("0.0.0.0:{}", ferry_proto::DEFAULT_PORT));
    let mut guard = state.lan_drop.lock().await;
    guard
        .start(device_alias, &bind, receive_dir, pin.as_deref())
        .await
}

#[tauri::command]
async fn stop_lan_drop_receiver(
    state: State<'_, AppState>,
) -> Result<lan_drop::LanDropStatus, String> {
    let mut guard = state.lan_drop.lock().await;
    guard.stop();
    Ok(guard.status())
}

#[tauri::command]
async fn list_lan_drop_received_files(
    state: State<'_, AppState>,
) -> Result<Vec<lan_drop::LanDropReceivedItem>, String> {
    let guard = state.lan_drop.lock().await;
    Ok(guard.received_files().await)
}

#[tauri::command]
fn verify_release_manifest(
    request: updater::DesktopUpdateCheckRequest,
) -> updater::DesktopUpdateCheckResult {
    updater::verify_desktop_release_manifest(&request)
}

#[tauri::command]
fn get_remote_assist_capabilities() -> remote_assist::RemoteAssistCapabilities {
    remote_assist::remote_assist_capabilities()
}

#[tauri::command]
fn validate_remote_assist_invite(
    invite_text: String,
    allowed_overlay_peers: Option<Vec<String>>,
) -> remote_assist::RemoteAssistInviteCheck {
    let peers = allowed_overlay_peers.unwrap_or_default();
    remote_assist::validate_remote_assist_invite(&invite_text, &peers)
}

fn focus_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn navigate_and_focus_main_window(app: &AppHandle, target_url: Option<Url>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if let Some(url) = target_url {
            let _ = window.navigate(url);
        }
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn active_local_server_url(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let mut guard = state.local_server.lock().ok()?;
    guard.status().url
}

fn handle_tray_menu_event(app: &AppHandle, item_id: &str) {
    match item_id {
        MENU_OPEN_PERSONAL_ASSISTANT => {
            let local_url = active_local_server_url(app);
            let launcher_url = app.state::<AppState>().launcher_url();
            let target = resolve_tray_target_url(
                local_url.as_deref(),
                launcher_url.as_ref(),
                Some(PERSONAL_TODAY_FRAGMENT),
                true,
            );
            navigate_and_focus_main_window(app, target);
        }
        MENU_OPEN_SETTINGS_CENTER => {
            let local_url = active_local_server_url(app);
            let launcher_url = app.state::<AppState>().launcher_url();
            let target = resolve_tray_target_url(
                local_url.as_deref(),
                launcher_url.as_ref(),
                Some(SETTINGS_FRAGMENT),
                true,
            );
            navigate_and_focus_main_window(app, target);
        }
        MENU_OPEN_WORKSPACE => {
            let local_url = active_local_server_url(app);
            let launcher_url = app.state::<AppState>().launcher_url();
            let target =
                resolve_tray_target_url(local_url.as_deref(), launcher_url.as_ref(), None, false);
            navigate_and_focus_main_window(app, target);
        }
        MENU_RETURN_TO_LAUNCHER => {
            let launcher_url = app.state::<AppState>().launcher_url();
            navigate_and_focus_main_window(app, launcher_url);
        }
        MENU_STOP_LOCAL_SERVER => {
            let state = app.state::<AppState>();
            let previous_port = state.stop_managed_local_server_only();
            if let Some(port) = previous_port {
                if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                    if let Ok(current_url) = window.url() {
                        if url_matches_loopback_port(&current_url, port) {
                            if let Some(launcher_url) = state.launcher_url() {
                                let _ = window.navigate(launcher_url);
                            }
                        }
                    }
                }
            }
            let _ = app.emit(LOCAL_SERVER_STATUS_EVENT, LocalServerStatus::default());
        }
        MENU_QUIT => {
            app.state::<AppState>().stop_local_server();
            app.exit(0);
        }
        _ => {}
    }
}

fn setup_system_tray(app: &AppHandle) -> tauri::Result<()> {
    let today_item = MenuItem::with_id(
        app,
        MENU_OPEN_PERSONAL_ASSISTANT,
        "Open Personal Assistant (#today)",
        true,
        None::<&str>,
    )?;
    let settings_item = MenuItem::with_id(
        app,
        MENU_OPEN_SETTINGS_CENTER,
        "Open Settings Center (#settings)",
        true,
        None::<&str>,
    )?;
    let workspace_item = MenuItem::with_id(
        app,
        MENU_OPEN_WORKSPACE,
        "Open Workspace",
        true,
        None::<&str>,
    )?;
    let nav_separator = PredefinedMenuItem::separator(app)?;
    let launcher_item = MenuItem::with_id(
        app,
        MENU_RETURN_TO_LAUNCHER,
        "Return to Launcher",
        true,
        None::<&str>,
    )?;
    let stop_item = MenuItem::with_id(
        app,
        MENU_STOP_LOCAL_SERVER,
        "Stop Local Server",
        true,
        None::<&str>,
    )?;
    let quit_separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit Workdeck", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &today_item,
            &settings_item,
            &workspace_item,
            &nav_separator,
            &launcher_item,
            &stop_item,
            &quit_separator,
            &quit_item,
        ],
    )?;

    let mut tray_builder = TrayIconBuilder::with_id("workdeck-tray")
        .menu(&menu)
        .tooltip("Workdeck")
        .show_menu_on_left_click(false)
        .on_menu_event(|app_handle, event| {
            handle_tray_menu_event(app_handle, event.id().as_ref());
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }

    let _tray = tray_builder.build(app)?;
    Ok(())
}

/// Boots the Workdeck Tauri 2 desktop application.
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(AppState::new())
        .setup(|app| {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                if let Ok(initial_url) = window.url() {
                    app.state::<AppState>().set_launcher_url(initial_url);
                }
            }
            setup_system_tray(app.handle())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_launcher_info,
            get_launcher_prefs,
            set_launcher_prefs,
            start_local_server,
            stop_local_server,
            get_local_server_status,
            probe_remote_server,
            probe_local_omlx,
            list_server_profiles,
            save_server_profile,
            delete_server_profile,
            open_workspace_url,
            open_personal_workspace,
            return_to_launcher,
            get_lan_drop_status,
            start_lan_drop_receiver,
            stop_lan_drop_receiver,
            list_lan_drop_received_files,
            verify_release_manifest,
            get_remote_assist_capabilities,
            validate_remote_assist_invite,
        ]);

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("workdeck-desktop failed to initialize: {err}");
            return;
        }
    };

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            app_handle.state::<AppState>().stop_local_server();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn unique_temp_dir(label: &str) -> Result<PathBuf, String> {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "workdeck-desktop-test-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).map_err(|err| format!("failed to create temp dir: {err}"))?;
        Ok(dir)
    }

    #[test]
    fn validate_server_url_accepts_https_and_loopback_http() -> Result<(), String> {
        let https = validate_server_url("https://workdeck.example.com")?;
        assert_eq!(https.scheme(), "https");
        assert_eq!(https.host_str(), Some("workdeck.example.com"));

        let https_port = validate_server_url("  https://team.example.com:8443/workspace#frag  ")?;
        assert_eq!(https_port.port(), Some(8443));
        assert_eq!(https_port.fragment(), None);

        let local_ip = validate_server_url("http://127.0.0.1:8787")?;
        assert_eq!(local_ip.scheme(), "http");
        assert_eq!(local_ip.port(), Some(8787));

        let localhost = validate_server_url("http://localhost:8787")?;
        assert_eq!(localhost.host_str(), Some("localhost"));

        let ipv6_loopback = validate_server_url("http://[::1]:8787")?;
        assert_eq!(ipv6_loopback.host_str(), Some("[::1]"));

        Ok(())
    }

    #[test]
    fn validate_server_url_rejects_unsafe_schemes_and_cleartext_remote() {
        let rejected = [
            "",
            "   ",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<h1>x</h1>",
            "ftp://workdeck.example.com",
            "http://workdeck.example.com",
            "http://198.51.100.10:8787",
            "https://alice:secret@workdeck.example.com",
            "https://alice@workdeck.example.com",
            "not-a-url",
        ];

        for candidate in rejected {
            assert!(
                validate_server_url(candidate).is_err(),
                "expected URL '{candidate}' to be rejected"
            );
        }
    }

    #[test]
    fn profile_persistence_roundtrip_and_delete() -> Result<(), String> {
        let dir = unique_temp_dir("profiles")?;
        let path = dir.join("profiles.json");

        assert!(load_profiles(&path)?.is_empty());

        let after_first = save_profile(&path, "Engineering Team", "https://workdeck.example.com/")?;
        assert_eq!(after_first.len(), 1);
        assert_eq!(after_first[0].name, "Engineering Team");
        assert_eq!(after_first[0].url, "https://workdeck.example.com");

        // Saving same URL updates name in place rather than duplicating.
        let after_update = save_profile(
            &path,
            "Platform Engineering",
            "https://workdeck.example.com",
        )?;
        assert_eq!(after_update.len(), 1);
        assert_eq!(after_update[0].name, "Platform Engineering");

        // Adding a loopback dev server keeps both profiles.
        let after_second = save_profile(&path, "", "http://127.0.0.1:8787")?;
        assert_eq!(after_second.len(), 2);

        let reloaded = load_profiles(&path)?;
        assert_eq!(reloaded.len(), 2);

        let remove_id = after_update[0].id.clone();
        let after_delete = delete_profile(&path, &remove_id)?;
        assert_eq!(after_delete.len(), 1);
        assert_eq!(after_delete[0].url, "http://127.0.0.1:8787");

        // Rejects unsafe URL on save.
        assert!(save_profile(&path, "Bad", "http://workdeck.example.com").is_err());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn resolve_server_binary_prefers_exe_dir_then_search_dirs_then_path() -> Result<(), String> {
        let dir = unique_temp_dir("sidecar")?;
        let exe_dir = dir.join("exe");
        let target_dir = dir.join("target");
        let path_dir = dir.join("path_bin");
        fs::create_dir_all(&exe_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&path_dir).map_err(|e| e.to_string())?;

        let suffix = std::env::consts::EXE_SUFFIX;
        let plain_name = format!("workdeck-server{suffix}");
        let triple = "x86_64-unknown-linux-gnu";
        let triple_name = format!("workdeck-server-{triple}{suffix}");

        // Nothing present initially.
        assert!(resolve_server_binary_in_dirs(
            Some(&exe_dir),
            std::slice::from_ref(&target_dir),
            Some(path_dir.as_os_str()),
            Some(triple),
        )
        .is_none());

        // Found in PATH fallback.
        let path_bin = path_dir.join(&plain_name);
        fs::write(&path_bin, b"stub").map_err(|e| e.to_string())?;
        let found_path = resolve_server_binary_in_dirs(
            Some(&exe_dir),
            std::slice::from_ref(&target_dir),
            Some(path_dir.as_os_str()),
            Some(triple),
        );
        assert_eq!(found_path, Some(path_bin));

        // Found in search_dirs with target triple (takes precedence over PATH).
        let target_bin = target_dir.join(&triple_name);
        fs::write(&target_bin, b"stub").map_err(|e| e.to_string())?;
        let found_target = resolve_server_binary_in_dirs(
            Some(&exe_dir),
            std::slice::from_ref(&target_dir),
            Some(path_dir.as_os_str()),
            Some(triple),
        );
        assert_eq!(found_target, Some(target_bin));

        // Found in exe_dir (highest precedence for bundled Tauri sidecar).
        let bundled_bin = exe_dir.join(&plain_name);
        fs::write(&bundled_bin, b"stub").map_err(|e| e.to_string())?;
        let found_bundled = resolve_server_binary_in_dirs(
            Some(&exe_dir),
            std::slice::from_ref(&target_dir),
            Some(path_dir.as_os_str()),
            Some(triple),
        );
        assert_eq!(found_bundled, Some(bundled_bin));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn probe_server_blocking_detects_loopback_health_endpoint() -> Result<(), String> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(|err| format!("bind failed: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("local_addr failed: {err}"))?
            .port();

        let server_thread = thread::spawn(move || {
            // Handle 2 connections: initial TCP reachability connect + /api/health GET
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                    let mut req_buf = [0u8; 512];
                    if let Ok(n) = stream.read(&mut req_buf) {
                        if n > 0 {
                            let body = r#"{"status":"ok","service":"workdeck-server"}"#;
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                }
            }
        });

        let result = probe_server_blocking(&format!("http://127.0.0.1:{port}"))?;
        assert!(result.reachable);
        assert!(result.health_ok);
        assert_eq!(result.scheme, "http");
        assert_eq!(result.host, "127.0.0.1");
        assert_eq!(result.port, port);

        let _ = server_thread.join();
        Ok(())
    }

    #[test]
    fn persistent_authority_dir_is_detached_sibling_of_workspace_data() -> Result<(), String> {
        let base = unique_temp_dir("authority-sibling")?;
        let data_dir = persistent_data_dir_from_base(&base);
        let authority_dir = persistent_authority_dir_from_base(&base);

        assert_eq!(data_dir, base.join(LOCAL_WORKSPACE_DIR_NAME));
        assert_eq!(authority_dir, base.join(LOCAL_AUTHORITY_DIR_NAME));
        assert_eq!(data_dir.parent(), authority_dir.parent());
        assert_ne!(data_dir, authority_dir);
        assert!(!authority_dir.starts_with(&data_dir));
        assert!(!data_dir.starts_with(&authority_dir));

        fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        prepare_detached_authority_dir(&authority_dir, Some(&data_dir))?;
        assert!(authority_dir.is_dir());

        #[cfg(unix)]
        {
            let mode = fs::metadata(&authority_dir)
                .map_err(|e| e.to_string())?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        // Overlapping or nested authority directories must fail closed.
        let nested_auth = data_dir.join(LOCAL_AUTHORITY_DIR_NAME);
        assert!(prepare_detached_authority_dir(&nested_auth, Some(&data_dir)).is_err());
        assert!(prepare_detached_authority_dir(&data_dir, Some(&data_dir)).is_err());

        let _ = fs::remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn probe_local_omlx_blocking_parses_loopback_models_response() -> Result<(), String> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(|err| format!("bind failed: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("local_addr failed: {err}"))?
            .port();

        let server_thread = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf);
                let body = r#"{"data":[{"id":"Qwen4-35B-A3B-oQ3e-mtp"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let result = probe_local_omlx_blocking(port);
        assert!(result.reachable);
        assert_eq!(result.base_url, format!("http://127.0.0.1:{port}"));
        assert_eq!(result.models, vec!["Qwen4-35B-A3B-oQ3e-mtp".to_string()]);
        assert!(result.error.is_none());

        let _ = server_thread.join();
        Ok(())
    }

    #[test]
    fn probe_local_omlx_with_settings_sends_bearer_and_supports_chunked_response(
    ) -> Result<(), String> {
        let dir = unique_temp_dir("omlx-settings")?;
        let settings_path = dir.join("settings.json");
        let fixture_token = "workdeck-test-local-token-9942";
        fs::write(
            &settings_path,
            format!(r#"{{"auth":{{"api_key":"{fixture_token}"}}}}"#),
        )
        .map_err(|e| e.to_string())?;

        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(|err| format!("bind failed: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("local_addr failed: {err}"))?
            .port();

        let expected_auth = format!("Authorization: Bearer {fixture_token}");
        let server_thread = thread::spawn(move || -> bool {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_text = String::from_utf8_lossy(&req_buf[..n]);
                let has_auth = req_text.contains(&expected_auth);
                let body = r#"{"data":[{"id":"Qwen4-35B-A3B-oQ3e-mtp"},{"id":"mlx-community/Llama-3.2-3B-Instruct"}]}"#;
                let chunk_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(chunk_resp.as_bytes());
                return has_auth;
            }
            false
        });

        let result = probe_local_omlx_with_settings(port, Some(&settings_path));
        let saw_auth = server_thread.join().unwrap_or(false);
        assert!(saw_auth);
        assert!(result.reachable);
        assert!(result.settings_file_found);
        assert_eq!(
            result.models,
            vec![
                "Qwen4-35B-A3B-oQ3e-mtp".to_string(),
                "mlx-community/Llama-3.2-3B-Instruct".to_string(),
            ]
        );
        let serialized = serde_json::to_string(&result).map_err(|e| e.to_string())?;
        assert!(!serialized.contains(fixture_token));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn probe_local_omlx_blocking_handles_unreachable_port_gracefully() -> Result<(), String> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(|err| format!("bind failed: {err}"))?;
        let closed_port = listener
            .local_addr()
            .map_err(|err| format!("local_addr failed: {err}"))?
            .port();
        drop(listener);

        let result = probe_local_omlx_blocking(closed_port);
        assert!(!result.reachable);
        assert_eq!(result.base_url, format!("http://127.0.0.1:{closed_port}"));
        assert!(result.models.is_empty());
        assert!(result.error.is_some());

        let zero_port = probe_local_omlx_blocking(0);
        assert!(!zero_port.reachable);
        assert!(zero_port.error.is_some());
        Ok(())
    }

    #[test]
    fn build_personal_workspace_url_appends_today_fragment() -> Result<(), String> {
        let personal = build_personal_workspace_url("http://127.0.0.1:8787")?;
        assert_eq!(personal.as_str(), "http://127.0.0.1:8787/#today");
        assert_eq!(personal.fragment(), Some("today"));

        let settings = build_settings_workspace_url("http://127.0.0.1:8787")?;
        assert_eq!(settings.as_str(), "http://127.0.0.1:8787/#settings");
        assert_eq!(settings.fragment(), Some("settings"));

        let custom =
            build_workspace_url_with_fragment("https://workdeck.example.com", Some("#today"))?;
        assert_eq!(custom.as_str(), "https://workdeck.example.com/#today");

        let custom_settings =
            build_workspace_url_with_fragment("https://workdeck.example.com", Some("#settings"))?;
        assert_eq!(
            custom_settings.as_str(),
            "https://workdeck.example.com/#settings"
        );

        assert!(
            build_workspace_url_with_fragment("http://127.0.0.1:8787", Some("bad<script>"))
                .is_err()
        );
        assert!(build_personal_workspace_url("http://workdeck.example.com").is_err());
        assert!(build_settings_workspace_url("http://workdeck.example.com").is_err());
        Ok(())
    }

    #[test]
    fn tray_target_url_resolution_and_port_matching() -> Result<(), String> {
        let launcher = Url::parse("tauri://localhost/").map_err(|e| e.to_string())?;

        // Active local server navigates to #today, #settings, or root /.
        assert_eq!(
            resolve_tray_target_url(
                Some("http://127.0.0.1:8787"),
                Some(&launcher),
                Some(PERSONAL_TODAY_FRAGMENT),
                true,
            )
            .map(|u| u.to_string()),
            Some("http://127.0.0.1:8787/#today".to_string())
        );
        assert_eq!(
            resolve_tray_target_url(
                Some("http://127.0.0.1:8787"),
                Some(&launcher),
                Some(SETTINGS_FRAGMENT),
                true,
            )
            .map(|u| u.to_string()),
            Some("http://127.0.0.1:8787/#settings".to_string())
        );
        assert_eq!(
            resolve_tray_target_url(Some("http://127.0.0.1:8787"), Some(&launcher), None, false)
                .map(|u| u.to_string()),
            Some("http://127.0.0.1:8787/".to_string())
        );

        // Stopped local server opens launcher for #today/#settings, and returns None for Open Workspace.
        assert_eq!(
            resolve_tray_target_url(None, Some(&launcher), Some(PERSONAL_TODAY_FRAGMENT), true),
            Some(launcher.clone())
        );
        assert_eq!(
            resolve_tray_target_url(None, Some(&launcher), Some(SETTINGS_FRAGMENT), true),
            Some(launcher.clone())
        );
        assert_eq!(
            resolve_tray_target_url(None, Some(&launcher), None, false),
            None
        );

        // Port matching strictly matches loopback HTTP on the stopped port.
        let matching = Url::parse("http://127.0.0.1:8787/#today").map_err(|e| e.to_string())?;
        let other_port = Url::parse("http://127.0.0.1:9999/#today").map_err(|e| e.to_string())?;
        let remote = Url::parse("https://workdeck.example.com:8787/").map_err(|e| e.to_string())?;
        assert!(url_matches_loopback_port(&matching, 8787));
        assert!(!url_matches_loopback_port(&other_port, 8787));
        assert!(!url_matches_loopback_port(&remote, 8787));
        Ok(())
    }

    #[test]
    fn launcher_prefs_atomic_save_reload_and_default_fallback() -> Result<(), String> {
        let dir = unique_temp_dir("launcher-prefs")?;
        let path = dir.join(LAUNCHER_PREFS_FILENAME);

        // Missing file falls back cleanly to default (`auto_open_today: false`).
        assert_eq!(load_launcher_prefs(&path), LauncherPrefs::default());

        // Empty or corrupt file falls back cleanly to default without panicking.
        fs::write(&path, "   \n").map_err(|e| e.to_string())?;
        assert_eq!(load_launcher_prefs(&path), LauncherPrefs::default());

        fs::write(&path, "{not-valid-json").map_err(|e| e.to_string())?;
        assert_eq!(load_launcher_prefs(&path), LauncherPrefs::default());

        // Atomic save and reload with `auto_open_today: true`.
        save_launcher_prefs(
            &path,
            &LauncherPrefs {
                auto_open_today: true,
            },
        )?;
        assert_eq!(
            load_launcher_prefs(&path),
            LauncherPrefs {
                auto_open_today: true,
            }
        );

        // Verify no leftover `.tmp.*` staging files remain in the config directory.
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "expected no temporary staging files, found {leftovers:?}"
        );

        // Atomic overwrite back to `false`.
        save_launcher_prefs(
            &path,
            &LauncherPrefs {
                auto_open_today: false,
            },
        )?;
        assert_eq!(
            load_launcher_prefs(&path),
            LauncherPrefs {
                auto_open_today: false,
            }
        );

        // When target path is a directory, rename fails cleanly without leaving `.tmp` behind.
        let dir_target = dir.join("not-a-file");
        fs::create_dir_all(&dir_target).map_err(|e| e.to_string())?;
        assert!(save_launcher_prefs(
            &dir_target,
            &LauncherPrefs {
                auto_open_today: true,
            }
        )
        .is_err());
        let leftovers_after_err: Vec<String> = fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(
            leftovers_after_err.is_empty(),
            "expected no temporary staging files after error, found {leftovers_after_err:?}"
        );

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
