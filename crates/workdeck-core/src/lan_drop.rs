//! LocalSend v2 compatible LAN Drop hub powered by `ferry-proto` and `ferry-lan`.
//!
//! Coordinates workspace-assisted peer discovery across enterprise VLANs (where
//! UDP multicast may be blocked) and manages consent-first receive sessions.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use chrono::{DateTime, Utc};
use ferry_lan::PeerRegistry;
use ferry_proto::{
    generate_fingerprint, DeviceAnnouncement, DeviceInfo, DeviceType, TransportProtocol,
    DEFAULT_PORT, LOCALSEND_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};

use crate::error::WorkdeckError;

/// Public snapshot of a discovered LAN Drop peer returned by `GET /api/lan-drop/info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanPeerView {
    /// LocalSend v2 device display alias.
    pub alias: String,
    /// Protocol version announced by the peer.
    pub version: String,
    /// Optional hardware/model string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    /// Optional LocalSend device category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_type: Option<DeviceType>,
    /// TOFU-pinned peer fingerprint.
    pub fingerprint: String,
    /// Observed source IP address.
    pub ip: String,
    /// Peer LocalSend v2 TCP port.
    pub port: u16,
    /// Advertised transport scheme (`http` or `https`).
    pub protocol: TransportProtocol,
    /// Timestamp when the peer was last observed.
    pub last_seen: DateTime<Utc>,
}

/// Aggregated LAN Drop hub snapshot exposed to desktop/web clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanDropSnapshot {
    /// LocalSend v2 compatible device metadata for this Workdeck node.
    pub local_device: DeviceInfo,
    /// Active TOFU-verified LAN peers known to this workspace.
    pub peers: Vec<LanPeerView>,
}

/// Workspace-assisted LocalSend v2 peer discovery hub.
#[derive(Debug)]
pub struct LanDropHub {
    local_announcement: DeviceAnnouncement,
    registry: PeerRegistry,
}

impl LanDropHub {
    /// Creates a new [`LanDropHub`] with a freshly generated ephemeral fingerprint.
    pub fn new(alias: impl Into<String>, port: u16) -> Self {
        let fingerprint = generate_fingerprint();
        let local_announcement = DeviceAnnouncement {
            alias: alias.into(),
            version: LOCALSEND_PROTOCOL_VERSION.to_string(),
            device_model: Some("Workdeck Workspace".into()),
            device_type: Some(DeviceType::Server),
            fingerprint: fingerprint.clone(),
            port: if port == 0 { DEFAULT_PORT } else { port },
            protocol: TransportProtocol::Https,
            download: false,
            announce: false,
        };
        Self {
            local_announcement,
            registry: PeerRegistry::new(fingerprint, 300),
        }
    }

    /// Registers or refreshes a LAN peer announcement with TOFU fingerprint verification.
    pub fn register_peer(
        &mut self,
        announcement: DeviceAnnouncement,
        source_ip: Option<IpAddr>,
    ) -> Result<bool, WorkdeckError> {
        let ip = source_ip.unwrap_or(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10)));
        let addr = SocketAddr::new(ip, announcement.port);
        self.registry
            .observe(announcement, addr, Utc::now())
            .map_err(|err| WorkdeckError::InvalidInput(err.to_string()))
    }

    /// Returns a live [`LanDropSnapshot`] after pruning stale peers.
    pub fn snapshot(&mut self) -> LanDropSnapshot {
        let _ = self.registry.prune_stale(Utc::now());
        let peers = self
            .registry
            .list_peers()
            .into_iter()
            .map(|p| LanPeerView {
                alias: p.announcement.alias.clone(),
                version: p.announcement.version.clone(),
                device_model: p.announcement.device_model.clone(),
                device_type: p.announcement.device_type,
                fingerprint: p.announcement.fingerprint.clone(),
                ip: p.source_addr.ip().to_string(),
                port: p.announcement.port,
                protocol: p.announcement.protocol,
                last_seen: p.last_seen,
            })
            .collect();
        LanDropSnapshot {
            local_device: DeviceInfo::from(&self.local_announcement),
            peers,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn registers_peers_and_enforces_tofu_fingerprint_pinning() {
        let mut hub = LanDropHub::new("Workdeck Hub", DEFAULT_PORT);
        let fp1 = generate_fingerprint();
        let peer = DeviceAnnouncement {
            alias: "Conference Panel 301".into(),
            version: LOCALSEND_PROTOCOL_VERSION.into(),
            device_model: Some("Android Panel".into()),
            device_type: Some(DeviceType::Headless),
            fingerprint: fp1,
            port: DEFAULT_PORT,
            protocol: TransportProtocol::Https,
            download: false,
            announce: true,
        };
        let ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 42));
        assert!(hub.register_peer(peer.clone(), Some(ip)).unwrap());
        assert_eq!(hub.snapshot().peers.len(), 1);

        let mut spoofed = peer;
        spoofed.fingerprint = generate_fingerprint();
        assert!(hub.register_peer(spoofed, Some(ip)).is_err());
    }
}
