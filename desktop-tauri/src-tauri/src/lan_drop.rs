//! Native LocalSend v2 compatible LAN Drop receiver for `workdeck-desktop`,
//! powered by `ferry-proto` and `ferry-lan`.

use std::path::PathBuf;
use std::sync::Arc;

use ferry_lan::{AutoApproveConsent, FerryServer};
use ferry_proto::{
    generate_fingerprint, DeviceAnnouncement, DeviceType, PinVerifier, ReceivePolicy,
    ReceiveSessionManager, TransportProtocol, LOCALSEND_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// Live status snapshot of the native desktop LocalSend v2 receiver.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanDropStatus {
    /// Whether the LocalSend v2 receiver is actively accepting connections.
    pub running: bool,
    /// Advertised device display alias.
    pub alias: Option<String>,
    /// Bound local TCP port.
    pub port: Option<u16>,
    /// Ephemeral peer fingerprint announced on LAN.
    pub fingerprint: Option<String>,
    /// Directory where verified files are atomically saved.
    pub receive_dir: Option<String>,
    /// Whether incoming sessions require a PIN code.
    pub pin_enabled: bool,
}

/// Serializable record of a file received and verified via Ferry LAN Drop.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanDropReceivedItem {
    /// LocalSend v2 session identifier.
    pub session_id: String,
    /// Per-file transfer identifier.
    pub file_id: String,
    /// Destination path where the file was atomically committed.
    pub saved_path: String,
    /// Exact verified byte length.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest computed while streaming.
    pub sha256_hex: String,
}

struct RunningReceiver {
    alias: String,
    port: u16,
    fingerprint: String,
    receive_dir: PathBuf,
    pin_enabled: bool,
    server: Arc<FerryServer>,
    task: JoinHandle<()>,
}

/// Lifecycle manager for the native desktop LocalSend v2 streaming receiver.
#[derive(Default)]
pub struct DesktopLanDropManager {
    active: Option<RunningReceiver>,
}

impl std::fmt::Debug for DesktopLanDropManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopLanDropManager")
            .field("running", &self.active.is_some())
            .finish()
    }
}

impl DesktopLanDropManager {
    /// Starts a LocalSend v2 compatible streaming receiver bound to `bind_addr` (e.g. `0.0.0.0:53317` or `127.0.0.1:0`).
    pub async fn start(
        &mut self,
        alias: String,
        bind_addr: &str,
        receive_dir: PathBuf,
        pin: Option<&str>,
    ) -> Result<LanDropStatus, String> {
        self.stop();

        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|err| format!("failed to bind LAN Drop receiver on {bind_addr}: {err}"))?;
        let local_port = listener
            .local_addr()
            .map_err(|err| format!("failed to inspect bound LAN Drop port: {err}"))?
            .port();

        let fingerprint = generate_fingerprint();
        let announcement = DeviceAnnouncement {
            alias: alias.clone(),
            version: LOCALSEND_PROTOCOL_VERSION.to_string(),
            device_model: Some("Workdeck Desktop".into()),
            device_type: Some(DeviceType::Desktop),
            fingerprint: fingerprint.clone(),
            port: local_port,
            protocol: TransportProtocol::Http,
            download: false,
            announce: true,
        };

        let pin_verifier = match pin {
            Some(code) if !code.trim().is_empty() => Some(
                PinVerifier::new(code.trim(), 5)
                    .map_err(|err| format!("invalid LAN Drop PIN: {err}"))?,
            ),
            _ => None,
        };
        let pin_enabled = pin_verifier.is_some();
        let sessions = ReceiveSessionManager::new(ReceivePolicy::default(), pin_verifier);
        let server = Arc::new(
            FerryServer::new(
                announcement,
                &receive_dir,
                sessions,
                Arc::new(AutoApproveConsent),
            )
            .map_err(|err| format!("failed to initialize LAN Drop server: {err}"))?,
        );

        let srv_clone = Arc::clone(&server);
        let task = tokio::spawn(async move {
            let _ = srv_clone.serve_tcp_listener(listener, None).await;
        });

        self.active = Some(RunningReceiver {
            alias,
            port: local_port,
            fingerprint,
            receive_dir,
            pin_enabled,
            server,
            task,
        });
        Ok(self.status())
    }

    /// Stops the active LAN Drop receiver, if running.
    pub fn stop(&mut self) {
        if let Some(running) = self.active.take() {
            running.task.abort();
        }
    }

    /// Returns the current [`LanDropStatus`].
    pub fn status(&self) -> LanDropStatus {
        match &self.active {
            Some(r) => LanDropStatus {
                running: true,
                alias: Some(r.alias.clone()),
                port: Some(r.port),
                fingerprint: Some(r.fingerprint.clone()),
                receive_dir: Some(r.receive_dir.to_string_lossy().into_owned()),
                pin_enabled: r.pin_enabled,
            },
            None => LanDropStatus::default(),
        }
    }

    /// Lists all verified files committed by the active receiver.
    pub async fn received_files(&self) -> Vec<LanDropReceivedItem> {
        let Some(running) = &self.active else {
            return Vec::new();
        };
        running
            .server
            .received_files()
            .await
            .into_iter()
            .map(|f| LanDropReceivedItem {
                session_id: f.session_id,
                file_id: f.file_id,
                saved_path: f.saved_path.to_string_lossy().into_owned(),
                size_bytes: f.size_bytes,
                sha256_hex: f.sha256_hex,
            })
            .collect()
    }
}

impl Drop for DesktopLanDropManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

    use ferry_lan::FerryClient;
    use ferry_proto::{FileMetadata, PrepareUploadRequest};
    use sha2::{Digest, Sha256};

    use super::*;

    #[tokio::test]
    async fn desktop_lan_drop_receives_pin_verified_file_atomically() {
        let dir = std::env::temp_dir().join(format!("workdeck-landrop-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let mut mgr = DesktopLanDropManager::default();
        let status = mgr
            .start(
                "Engineer Desktop".into(),
                "127.0.0.1:0",
                dir.clone(),
                Some("246810"),
            )
            .await
            .unwrap();
        assert!(status.running);
        assert!(status.pin_enabled);
        let port = status.port.unwrap();

        let client = FerryClient::new(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)));
        let info = client.fetch_info().await.unwrap();
        assert_eq!(info.alias, "Engineer Desktop");

        let payload = b"hardware schematic export v1.4";
        let digest = hex::encode(Sha256::digest(payload));
        let mut files = BTreeMap::new();
        files.insert(
            "sch1".into(),
            FileMetadata {
                id: "sch1".into(),
                file_name: "schematic.pdf".into(),
                size: u64::try_from(payload.len()).unwrap(),
                file_type: "application/pdf".into(),
                sha256: Some(digest.clone()),
                preview: None,
                metadata: None,
            },
        );
        let req = PrepareUploadRequest {
            info: DeviceAnnouncement {
                alias: "Phone Sender".into(),
                version: LOCALSEND_PROTOCOL_VERSION.into(),
                device_model: Some("Mobile".into()),
                device_type: Some(DeviceType::Mobile),
                fingerprint: generate_fingerprint(),
                port: 53318,
                protocol: TransportProtocol::Http,
                download: false,
                announce: false,
            },
            files,
        };

        let prep = client.prepare_upload(&req, Some("246810")).await.unwrap();
        let token = prep.files.get("sch1").unwrap();
        client
            .upload_bytes(&prep.session_id, "sch1", token, payload)
            .await
            .unwrap();

        let items = mgr.received_files().await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].sha256_hex, digest);
        assert_eq!(fs::read(&items[0].saved_path).unwrap(), payload);

        mgr.stop();
        assert!(!mgr.status().running);
        let _ = fs::remove_dir_all(&dir);
    }
}
