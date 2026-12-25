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
//! - Native system tray menu (`Open Workdeck`, `Switch Server / Launcher`, `Quit Workdeck`)

pub mod lan_drop;
pub mod remote_assist;
pub mod updater;

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewWindow};
use url::{Host, Url};

/// Application version synchronized with Cargo package version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const MENU_OPEN_WORKDECK: &str = "open_workdeck";
const MENU_SWITCH_LAUNCHER: &str = "switch_launcher";
const MENU_QUIT: &str = "quit_workdeck";
const MAIN_WINDOW_LABEL: &str = "main";
const PROFILES_FILENAME: &str = "profiles.json";
const LOCAL_WORKSPACE_DIR_NAME: &str = "workspace-data";
const LAN_DROP_DIR_NAME: &str = "lan-drop";
const HEALTH_POLL_TIMEOUT: Duration = Duration::from_secs(12);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(120);
const REMOTE_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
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
    /// Suggested OS app data directory path used for persistent local server mode.
    pub data_dir_hint: Option<String>,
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

/// Managed lifecycle state for the bundled local `workdeck-server` child process.
#[derive(Debug, Default)]
pub struct LocalServerManager {
    child: Option<Child>,
    port: Option<u16>,
    demo: bool,
    data_dir: Option<PathBuf>,
    binary_path: Option<PathBuf>,
}

impl LocalServerManager {
    /// Starts `workdeck-server` on an ephemeral `127.0.0.1` port and waits for `/api/health`.
    pub fn start(
        &mut self,
        binary: PathBuf,
        demo: bool,
        data_dir: Option<PathBuf>,
        web_dir: Option<PathBuf>,
    ) -> Result<LocalServerStatus, String> {
        self.stop();

        let port = allocate_loopback_port()?;
        let effective_data_dir = if demo {
            None
        } else {
            if let Some(ref dir) = data_dir {
                fs::create_dir_all(dir)
                    .map_err(|err| format!("failed to create workspace data directory: {err}"))?;
            }
            data_dir
        };

        let mut cmd = Command::new(&binary);
        cmd.arg("--bind").arg(format!("127.0.0.1:{port}"));
        if demo {
            cmd.arg("--demo");
        } else if let Some(ref dir) = effective_data_dir {
            cmd.arg("--data-dir").arg(dir);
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

fn write_profiles_atomic(path: &Path, profiles: &[ServerProfile]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create config directory: {err}"))?;
    }

    let payload = serde_json::to_string_pretty(profiles)
        .map_err(|err| format!("failed to serialize server profiles: {err}"))?;

    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, format!("{payload}\n"))
        .map_err(|err| format!("failed to write temporary profiles file: {err}"))?;

    if fs::rename(&tmp_path, path).is_err() {
        // Fallback for Windows when replacing an existing destination file.
        fs::write(path, format!("{payload}\n"))
            .map_err(|err| format!("failed to persist server profiles: {err}"))?;
        let _ = fs::remove_file(&tmp_path);
    }

    Ok(())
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

    write_profiles_atomic(path, &profiles)?;
    Ok(profiles)
}

/// Deletes a server profile by `id` from `path` and returns the remaining profiles.
pub fn delete_profile(path: &Path, id: &str) -> Result<Vec<ServerProfile>, String> {
    let mut profiles = load_profiles(path)?;
    profiles.retain(|p| p.id != id);
    write_profiles_atomic(path, &profiles)?;
    Ok(profiles)
}

fn profiles_path_for(app: &AppHandle) -> Result<PathBuf, String> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("failed to resolve app config directory: {err}"))?;
    Ok(config_dir.join(PROFILES_FILENAME))
}

fn persistent_data_dir_for(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(LOCAL_WORKSPACE_DIR_NAME))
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

    let data_dir_hint = persistent_data_dir_for(&app).map(|dir| dir.to_string_lossy().into_owned());

    Ok(LauncherInfo {
        app_version: APP_VERSION.to_string(),
        sidecar_available: sidecar.is_some(),
        sidecar_path: sidecar.map(|p| p.to_string_lossy().into_owned()),
        local_server,
        profiles,
        data_dir_hint,
        target_arch: updater::current_target_arch().to_string(),
        remote_assist: remote_assist::remote_assist_capabilities(),
    })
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

    let data_dir = if demo {
        None
    } else {
        Some(
            persistent_data_dir_for(&app)
                .ok_or_else(|| "failed to resolve OS app data directory".to_string())?,
        )
    };

    let resource_dir = app.path().resource_dir().ok();
    let web_dir = resolve_web_dir(resource_dir.as_deref(), exe_dir.as_deref());
    let manager = Arc::clone(&state.local_server);

    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = manager
            .lock()
            .map_err(|_| "local server state lock poisoned".to_string())?;
        guard.start(binary, demo, data_dir, web_dir)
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
fn open_workspace_url(window: WebviewWindow, url: String) -> Result<(), String> {
    let parsed = validate_server_url(&url)?;
    window
        .navigate(parsed)
        .map_err(|err| format!("failed to navigate to workspace URL: {err}"))?;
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

fn handle_tray_menu_event(app: &AppHandle, item_id: &str) {
    match item_id {
        MENU_OPEN_WORKDECK => focus_main_window(app),
        MENU_SWITCH_LAUNCHER => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                let state = app.state::<AppState>();
                if let Some(url) = state.launcher_url() {
                    let _ = window.navigate(url);
                }
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
        MENU_QUIT => {
            app.state::<AppState>().stop_local_server();
            app.exit(0);
        }
        _ => {}
    }
}

fn setup_system_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item =
        MenuItem::with_id(app, MENU_OPEN_WORKDECK, "Open Workdeck", true, None::<&str>)?;
    let switch_item = MenuItem::with_id(
        app,
        MENU_SWITCH_LAUNCHER,
        "Switch Server / Launcher",
        true,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit Workdeck", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &switch_item, &separator, &quit_item])?;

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
            start_local_server,
            stop_local_server,
            get_local_server_status,
            probe_remote_server,
            list_server_profiles,
            save_server_profile,
            delete_server_profile,
            open_workspace_url,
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
}
