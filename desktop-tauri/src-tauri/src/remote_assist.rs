//! Attended Remote Assistance capability reporting and one-use invitation validation
//! for `workdeck-desktop`, powered by `telepane-desktop` on macOS/Windows with a
//! compile-safe Linux stub (`MIT OR Apache-2.0`).
//!
//! Security invariants:
//! - Explicit per-session host consent is mandatory.
//! - Invitations follow `tp1/<ipv4>:<port>/<base64url-32-byte-key>` (<= 96 bytes).
//! - Unprivileged TCP ports (`>= 1024`) only.
//! - Private LAN IPv4 addresses or explicitly allowlisted RFC 6598 CGNAT (`100.64.0.0/10`)
//!   overlay peers only; public, loopback, link-local, and multicast addresses are rejected.
//! - The 32-byte pre-shared Noise invitation key is decoded into a zeroizing buffer and is
//!   NEVER logged, echoed in errors, or returned in structured output.

use std::net::{Ipv4Addr, SocketAddrV4};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Maximum permitted byte length of a Telepane v1 invitation string (matches `telepane-desktop`).
const MAX_INVITE_LEN: usize = 96;

/// Exact base64url (unpadded) character length of a 32-byte pre-shared Noise key.
const EXPECTED_KEY_B64_LEN: usize = 43;

/// Minimum allowed TCP port for remote assistance invitations.
const MIN_ALLOWED_PORT: u16 = 1024;

/// Platform capability and security-posture descriptor for Attended Remote Assistance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteAssistCapabilities {
    /// Whether native attended remote assistance (`telepane-desktop`) is supported on this OS.
    pub supported: bool,
    /// Target operating system identifier (`"macos"`, `"windows"`, `"linux"`, etc.).
    pub platform: String,
    /// Whether interactive host consent is strictly enforced on every incoming connection.
    pub consent_required: bool,
    /// Whether connections are restricted exclusively to private LAN or explicit overlay peers.
    pub private_network_only: bool,
    /// Human-readable capability and permission notes.
    pub notes: String,
}

/// Non-secret validation outcome for a Telepane v1 remote assistance invitation.
///
/// Guarantees that the invitation's 32-byte pre-shared secret key is NEVER returned.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteAssistInviteCheck {
    /// Whether the invitation syntax, port, network scope, and key encoding are valid.
    pub valid: bool,
    /// Validated `<ipv4>:<port>` host endpoint when `valid` is `true`.
    pub host_addr: Option<String>,
    /// Classified network scope (`"private_lan"` or `"cgnat_overlay"`) when `valid` is `true`.
    pub network_scope: Option<String>,
    /// Safe, secret-free rejection reason when `valid` is `false`.
    pub error: Option<String>,
}

impl RemoteAssistInviteCheck {
    fn rejected(reason: impl Into<String>) -> Self {
        Self {
            valid: false,
            host_addr: None,
            network_scope: None,
            error: Some(reason.into()),
        }
    }
}

/// Returns `true` if `ip` belongs to the RFC 6598 Shared Address Space (`100.64.0.0/10`),
/// used by private overlay networks (e.g., Tailscale/WireGuard overlays).
pub const fn is_cgnat_shared_space(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [100, 64..=127, _, _])
}

/// Pure platform capability descriptor for a given OS identifier.
pub fn capabilities_for_platform(os: &str) -> RemoteAssistCapabilities {
    match os {
        "macos" => RemoteAssistCapabilities {
            supported: true,
            platform: "macos".to_string(),
            consent_required: true,
            private_network_only: true,
            notes: "Attended single-display remote assistance powered by Telepane (Noise PSK, 2-minute one-use invitations, explicit per-session consent, macOS Screen Recording & Accessibility permission gated, private LAN or explicit 100.64.0.0/10 overlay peers only).".to_string(),
        },
        "windows" => RemoteAssistCapabilities {
            supported: true,
            platform: "windows".to_string(),
            consent_required: true,
            private_network_only: true,
            notes: "Attended single-display remote assistance powered by Telepane (Noise PSK, 2-minute one-use invitations, explicit per-session consent, private LAN or explicit 100.64.0.0/10 overlay peers only).".to_string(),
        },
        other => RemoteAssistCapabilities {
            supported: false,
            platform: other.to_string(),
            consent_required: true,
            private_network_only: true,
            notes: "Attended remote assistance via Telepane is supported on macOS and Windows; Linux desktop capture and input dispatch are not enabled in this build.".to_string(),
        },
    }
}

/// Returns the Attended Remote Assistance capabilities for the current build target OS.
pub fn remote_assist_capabilities() -> RemoteAssistCapabilities {
    #[cfg(target_os = "macos")]
    {
        capabilities_for_platform("macos")
    }
    #[cfg(target_os = "windows")]
    {
        capabilities_for_platform("windows")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        capabilities_for_platform(std::env::consts::OS)
    }
}

/// Binds a live one-use attended remote assistance host invitation via `telepane-desktop`
/// on supported desktop platforms (macOS & Windows).
///
/// The caller must never log or persist the returned invitation string.
#[cfg(any(windows, target_os = "macos"))]
pub fn bind_attended_host_invitation(
    local_ip: Ipv4Addr,
    overlay_peers: &[Ipv4Addr],
) -> Result<(telepane_desktop::Invitation, String), String> {
    if is_cgnat_shared_space(local_ip) {
        telepane_desktop::Invitation::bind_overlay(local_ip, overlay_peers.to_vec())
            .map_err(|err| format!("failed to bind overlay remote assist invitation: {err}"))
    } else {
        telepane_desktop::Invitation::bind(local_ip)
            .map_err(|err| format!("failed to bind private-LAN remote assist invitation: {err}"))
    }
}

/// Validates a Telepane v1 attended remote assistance invitation (`tp1/<ipv4>:<port>/<key>`).
///
/// Enforces:
/// - Maximum invitation length of 96 bytes and strict `tp1/<ipv4>:<port>/<key>` structure
/// - Unprivileged TCP port (`>= 1024`)
/// - Private LAN IPv4 address OR RFC 6598 CGNAT (`100.64.0.0/10`) address explicitly listed in
///   `allowed_overlay_peers`
/// - Valid 32-byte unpadded base64url pre-shared key (zeroized immediately after verification)
///
/// Never logs, echoes, or returns the secret invitation key.
pub fn validate_remote_assist_invite(
    invite_text: &str,
    allowed_overlay_peers: &[String],
) -> RemoteAssistInviteCheck {
    let trimmed = invite_text.trim();
    if trimmed.is_empty() {
        return RemoteAssistInviteCheck::rejected("invitation code must not be empty");
    }
    if trimmed.len() > MAX_INVITE_LEN {
        return RemoteAssistInviteCheck::rejected(
            "invitation code exceeds maximum length (96 bytes)",
        );
    }

    let Some(rest) = trimmed.strip_prefix("tp1/") else {
        return RemoteAssistInviteCheck::rejected(
            "invalid invitation format: expected 'tp1/<ipv4>:<port>/<base64url-key>'",
        );
    };
    let Some((addr_part, key_part)) = rest.split_once('/') else {
        return RemoteAssistInviteCheck::rejected(
            "invalid invitation format: expected 'tp1/<ipv4>:<port>/<base64url-key>'",
        );
    };
    if key_part.contains('/') {
        return RemoteAssistInviteCheck::rejected(
            "invalid invitation format: unexpected extra path segment",
        );
    }

    let addr: SocketAddrV4 = match addr_part.parse() {
        Ok(parsed) => parsed,
        Err(_) => {
            return RemoteAssistInviteCheck::rejected(
                "invalid host endpoint in invitation (expected IPv4 <address>:<port>)",
            );
        }
    };

    if addr.port() < MIN_ALLOWED_PORT {
        return RemoteAssistInviteCheck::rejected(
            "invitation port must be >= 1024 (unprivileged port required)",
        );
    }

    let mut parsed_overlay_peers = Vec::with_capacity(allowed_overlay_peers.len());
    for raw_peer in allowed_overlay_peers {
        let peer_trimmed = raw_peer.trim();
        if peer_trimmed.is_empty() {
            continue;
        }
        match peer_trimmed.parse::<Ipv4Addr>() {
            Ok(peer_ip) => parsed_overlay_peers.push(peer_ip),
            Err(_) => {
                return RemoteAssistInviteCheck::rejected(
                    "allowed_overlay_peers contains an invalid IPv4 address",
                );
            }
        }
    }

    let host_ip = *addr.ip();
    let network_scope = if host_ip.is_private() {
        "private_lan"
    } else if is_cgnat_shared_space(host_ip) {
        if parsed_overlay_peers.contains(&host_ip) {
            "cgnat_overlay"
        } else {
            return RemoteAssistInviteCheck::rejected(
                "CGNAT overlay address (100.64.0.0/10) requires explicit membership in allowed_overlay_peers",
            );
        }
    } else {
        return RemoteAssistInviteCheck::rejected(
            "remote assistance requires a private LAN IPv4 address or an explicitly allowlisted 100.64.0.0/10 overlay peer",
        );
    };

    if key_part.len() != EXPECTED_KEY_B64_LEN {
        return RemoteAssistInviteCheck::rejected(
            "invalid invitation key: expected 32-byte unpadded base64url secret",
        );
    }

    let mut decoded_secret = Zeroizing::new([0u8; 32]);
    let decoded_len = match URL_SAFE_NO_PAD.decode_slice(key_part, decoded_secret.as_mut()) {
        Ok(n) => n,
        Err(_) => {
            return RemoteAssistInviteCheck::rejected(
                "invalid invitation key: expected 32-byte unpadded base64url secret",
            );
        }
    };
    if decoded_len != 32 {
        return RemoteAssistInviteCheck::rejected(
            "invalid invitation key: expected 32-byte unpadded base64url secret",
        );
    }
    drop(decoded_secret);

    RemoteAssistInviteCheck {
        valid: true,
        host_addr: Some(addr.to_string()),
        network_scope: Some(network_scope.to_string()),
        error: None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn sample_secret_b64() -> String {
        let secret = [0x5Au8; 32];
        URL_SAFE_NO_PAD.encode(secret)
    }

    fn build_invite(ip: Ipv4Addr, port: u16, key_b64: &str) -> String {
        format!("tp1/{ip}:{port}/{key_b64}")
    }

    #[test]
    fn capabilities_reflect_platform_support() {
        let mac = capabilities_for_platform("macos");
        assert!(mac.supported);
        assert_eq!(mac.platform, "macos");
        assert!(mac.consent_required);
        assert!(mac.private_network_only);

        let win = capabilities_for_platform("windows");
        assert!(win.supported);
        assert_eq!(win.platform, "windows");
        assert!(win.consent_required);
        assert!(win.private_network_only);

        let linux = capabilities_for_platform("linux");
        assert!(!linux.supported);
        assert_eq!(linux.platform, "linux");
        assert!(linux.consent_required);
        assert!(linux.private_network_only);
        assert!(linux.notes.contains("Linux"));

        let current = remote_assist_capabilities();
        assert_eq!(current.supported, cfg!(any(windows, target_os = "macos")));
    }

    #[test]
    fn private_lan_invite_validates_and_never_leaks_secret() {
        let key_b64 = sample_secret_b64();
        // Construct RFC 1918 private LAN address via octets (clean-room hygiene).
        let lan_ip = Ipv4Addr::from(0xac10_002a);
        assert!(lan_ip.is_private());
        let invite = build_invite(lan_ip, 49152, &key_b64);

        let result = validate_remote_assist_invite(&invite, &[]);
        assert!(result.valid);
        assert_eq!(result.host_addr, Some(format!("{lan_ip}:49152")));
        assert_eq!(result.network_scope.as_deref(), Some("private_lan"));
        assert!(result.error.is_none());

        let json = serde_json::to_string(&result).unwrap();
        let debug = format!("{result:?}");
        assert!(!json.contains(&key_b64));
        assert!(!debug.contains(&key_b64));
    }

    #[test]
    fn public_loopback_and_privileged_port_invites_are_rejected() {
        let key_b64 = sample_secret_b64();

        // Public RFC 5737 TEST-NET-3 IP is rejected even if listed as an overlay peer.
        let public_ip = Ipv4Addr::new(203, 0, 113, 10);
        let public_invite = build_invite(public_ip, 49152, &key_b64);
        let public_res = validate_remote_assist_invite(&public_invite, &[public_ip.to_string()]);
        assert!(!public_res.valid);
        assert!(public_res.host_addr.is_none());
        assert!(!format!("{public_res:?}").contains(&key_b64));

        // Loopback 127.0.0.1 is rejected even if passed in allowed_overlay_peers.
        let loopback_invite = build_invite(Ipv4Addr::LOCALHOST, 49152, &key_b64);
        let loopback_res =
            validate_remote_assist_invite(&loopback_invite, &["127.0.0.1".to_string()]);
        assert!(!loopback_res.valid);

        // Privileged port (< 1024) on a private LAN IP is rejected.
        let lan_ip = Ipv4Addr::from(0xc0a8_0105);
        assert!(lan_ip.is_private());
        for port in [0u16, 80, 443, 1023] {
            let low_port_invite = build_invite(lan_ip, port, &key_b64);
            let res = validate_remote_assist_invite(&low_port_invite, &[]);
            assert!(!res.valid, "port {port} should be rejected");
            assert!(res.error.as_deref().unwrap_or_default().contains("1024"));
            assert!(!format!("{res:?}").contains(&key_b64));
        }
    }

    #[test]
    fn cgnat_overlay_requires_explicit_allowlist_membership() {
        let key_b64 = sample_secret_b64();
        let overlay_peer = Ipv4Addr::new(100, 64, 12, 34);
        let other_peer = Ipv4Addr::new(100, 64, 12, 99);
        let outside_cgnat = Ipv4Addr::new(100, 128, 0, 1);

        let invite = build_invite(overlay_peer, 52000, &key_b64);

        // Rejected when allowlist is empty.
        let denied_empty = validate_remote_assist_invite(&invite, &[]);
        assert!(!denied_empty.valid);
        assert!(denied_empty
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("100.64.0.0/10"));

        // Rejected when allowlist contains only another peer.
        let denied_other = validate_remote_assist_invite(&invite, &[other_peer.to_string()]);
        assert!(!denied_other.valid);

        // Accepted when explicitly allowlisted.
        let allowed = validate_remote_assist_invite(&invite, &[overlay_peer.to_string()]);
        assert!(allowed.valid);
        assert_eq!(allowed.host_addr.as_deref(), Some("100.64.12.34:52000"));
        assert_eq!(allowed.network_scope.as_deref(), Some("cgnat_overlay"));
        assert!(!serde_json::to_string(&allowed).unwrap().contains(&key_b64));

        // 100.128.0.1 is outside 100.64.0.0/10 and must stay rejected even if listed.
        let outside_invite = build_invite(outside_cgnat, 52000, &key_b64);
        let outside_res =
            validate_remote_assist_invite(&outside_invite, &[outside_cgnat.to_string()]);
        assert!(!outside_res.valid);
    }

    #[test]
    fn malformed_invites_and_bad_keys_are_rejected_without_leaking_secret() {
        let lan_ip = Ipv4Addr::from(0x0a01_0203);
        assert!(lan_ip.is_private());

        let secret_marker = "SuperSecretMarkerNotToBeEchoed1234567890123";
        let malformed_cases = [
            "".to_string(),
            "not-a-telepane-invite".to_string(),
            format!("tp2/{lan_ip}:49152/{}", sample_secret_b64()),
            format!("tp1/{lan_ip}:49152"),
            format!("tp1/{lan_ip}:49152/{}/extra", sample_secret_b64()),
            format!("tp1/{lan_ip}:49152/shortkey"),
            format!("tp1/{lan_ip}:49152/{secret_marker}===="),
            format!("tp1/{lan_ip}:49152/!!!not-base64url-characters-at-all-01234567"),
            format!("tp1/{lan_ip}:49152/{}", "A".repeat(80)),
        ];

        for candidate in &malformed_cases {
            let res = validate_remote_assist_invite(candidate, &[]);
            assert!(!res.valid, "expected malformed invite to be rejected");
            let serialized = serde_json::to_string(&res).unwrap();
            assert!(!serialized.contains(secret_marker));
            assert!(!serialized.contains(&sample_secret_b64()));
        }

        // Invalid entry in allowed_overlay_peers is cleanly rejected.
        let valid_invite = build_invite(lan_ip, 49152, &sample_secret_b64());
        let bad_peer_res = validate_remote_assist_invite(&valid_invite, &["not-an-ip".to_string()]);
        assert!(!bad_peer_res.valid);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn telepane_desktop_host_bind_rejects_public_ip() {
        let err = bind_attended_host_invitation(Ipv4Addr::new(203, 0, 113, 1), &[]);
        assert!(err.is_err());
    }
}
