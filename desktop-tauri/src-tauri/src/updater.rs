//! Clean-room Ed25519 Signed Release Manifest Verifier for `workdeck-desktop`,
//! powered by `weir-manifest` (`MIT OR Apache-2.0`).
//!
//! Enforces:
//! - Strict Ed25519 signature verification (`weir-release-manifest-v2` domain binding)
//! - Weak small-order Ed25519 public key rejection
//! - Publication & expiry timestamp windows
//! - Exact release channel pinning (anti cross-channel substitution)
//! - Strict monotonic SemVer anti-downgrade & `min_compatible_version` floor
//! - Target OS/architecture artifact matching with verified SHA-256 & byte length

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use weir_manifest::{ManifestVerifier, SemVer, SignedReleaseManifest};

/// Input payload for cryptographic desktop release manifest verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopUpdateCheckRequest {
    /// Raw JSON string encoding a [`weir_manifest::SignedReleaseManifest`].
    pub manifest_json: String,
    /// Pinned 64-character hexadecimal Ed25519 verifying key.
    pub verifying_key_hex: String,
    /// Expected pinned release channel (e.g., `"stable"`).
    pub expected_channel: String,
    /// Expected CPU architecture label (e.g., `"aarch64"`, `"x86_64"`), or explicit `"<os>/<arch>"`.
    pub expected_arch: String,
    /// Optional currently installed semantic version override; defaults to [`crate::APP_VERSION`].
    #[serde(default)]
    pub current_version: Option<String>,
}

/// Structured outcome of verifying a signed Weir desktop release manifest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopUpdateCheckResult {
    /// Whether cryptographic signature, freshness, channel, anti-downgrade, and target artifact all passed.
    pub verified: bool,
    /// Whether the verified manifest version is strictly newer than `current_version`.
    pub update_available: bool,
    /// Normalized current desktop version evaluated against the manifest.
    pub current_version: String,
    /// Verified release version declared in the signed manifest, if verification succeeded.
    pub manifest_version: Option<String>,
    /// Verified single-component artifact filename / release reference from the signed manifest.
    pub artifact_url: Option<String>,
    /// Verified 64-character lowercase SHA-256 hex digest of the target artifact.
    pub artifact_sha256: Option<String>,
    /// Verified exact byte length of the target artifact.
    pub artifact_size_bytes: Option<u64>,
    /// Human-readable verification failure reason when `verified` is `false`.
    pub error: Option<String>,
}

impl DesktopUpdateCheckResult {
    fn failed(current_version: String, error: String) -> Self {
        Self {
            verified: false,
            update_available: false,
            current_version,
            manifest_version: None,
            artifact_url: None,
            artifact_sha256: None,
            artifact_size_bytes: None,
            error: Some(error),
        }
    }
}

/// Returns the canonical Weir `target_os` label for the current desktop build.
pub fn current_target_os() -> &'static str {
    std::env::consts::OS
}

/// Returns the canonical Weir `target_arch` label for the current desktop build.
pub fn current_target_arch() -> &'static str {
    std::env::consts::ARCH
}

fn resolve_target<'a>(
    expected_arch: &'a str,
    default_os: &'a str,
) -> Result<(&'a str, &'a str), String> {
    let trimmed = expected_arch.trim();
    if trimmed.is_empty() {
        return Err("expected_arch must not be empty".to_string());
    }
    if let Some((os, arch)) = trimmed.split_once('/') {
        let os = os.trim();
        let arch = arch.trim();
        if os.is_empty() || arch.is_empty() || arch.contains('/') {
            return Err(format!("invalid target specification '{trimmed}'"));
        }
        Ok((os, arch))
    } else {
        Ok((default_os, trimmed))
    }
}

/// Verifies a signed Weir release manifest for the current desktop platform at `Utc::now()`.
///
/// Rejects invalid JSON, malformed or weak Ed25519 keys, bad signatures, expired or
/// not-yet-valid manifests, mismatched release channels, SemVer downgrades, compatibility
/// floor violations, and missing target artifacts without panicking.
pub fn verify_desktop_release_manifest(
    req: &DesktopUpdateCheckRequest,
) -> DesktopUpdateCheckResult {
    verify_desktop_release_manifest_at(req, current_target_os(), Utc::now())
}

/// Deterministic verifier accepting an explicit `default_target_os` and verification clock `now`.
pub fn verify_desktop_release_manifest_at(
    req: &DesktopUpdateCheckRequest,
    default_target_os: &str,
    now: DateTime<Utc>,
) -> DesktopUpdateCheckResult {
    let current_raw = req
        .current_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(crate::APP_VERSION);

    let current_semver = match SemVer::parse(current_raw) {
        Ok(ver) => ver,
        Err(err) => {
            return DesktopUpdateCheckResult::failed(
                current_raw.to_string(),
                format!("invalid current_version: {err}"),
            );
        }
    };
    let current_version = current_semver.to_string();

    let expected_channel = req.expected_channel.trim();
    if expected_channel.is_empty() {
        return DesktopUpdateCheckResult::failed(
            current_version,
            "expected_channel must not be empty".to_string(),
        );
    }

    let (target_os, target_arch) = match resolve_target(&req.expected_arch, default_target_os) {
        Ok(pair) => pair,
        Err(err) => return DesktopUpdateCheckResult::failed(current_version, err),
    };

    let key_hex = req.verifying_key_hex.trim();
    if key_hex.is_empty() {
        return DesktopUpdateCheckResult::failed(
            current_version,
            "verifying_key_hex must not be empty".to_string(),
        );
    }

    let manifest_json = req.manifest_json.trim();
    if manifest_json.is_empty() {
        return DesktopUpdateCheckResult::failed(
            current_version,
            "manifest_json must not be empty".to_string(),
        );
    }

    let signed: SignedReleaseManifest = match serde_json::from_str(manifest_json) {
        Ok(parsed) => parsed,
        Err(err) => {
            return DesktopUpdateCheckResult::failed(
                current_version,
                format!("invalid signed release manifest JSON: {err}"),
            );
        }
    };

    let mut pinned = BTreeMap::new();
    pinned.insert(signed.key_id.clone(), key_hex.to_string());
    let verifier = match ManifestVerifier::from_pinned_keys_hex(&pinned) {
        Ok(v) => v,
        Err(err) => {
            return DesktopUpdateCheckResult::failed(
                current_version,
                format!("invalid verifying key or key_id: {err}"),
            );
        }
    };

    let verified_version =
        match verifier.verify_upgrade_for_channel(&signed, expected_channel, current_semver, now) {
            Ok(ver) => ver,
            Err(err) => {
                return DesktopUpdateCheckResult::failed(current_version, err.to_string());
            }
        };

    let Some(artifact) = signed.manifest.artifact_for(target_os, target_arch) else {
        return DesktopUpdateCheckResult::failed(
            current_version,
            format!("no signed artifact found for target '{target_os}/{target_arch}'"),
        );
    };

    DesktopUpdateCheckResult {
        verified: true,
        update_available: verified_version > current_semver,
        current_version,
        manifest_version: Some(verified_version.to_string()),
        artifact_url: Some(artifact.filename.clone()),
        artifact_sha256: Some(artifact.sha256_hex.clone()),
        artifact_size_bytes: Some(artifact.size_bytes),
        error: None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use chrono::Duration;
    use weir_manifest::{sha256_hex, ArtifactEntry, ManifestSigner, ReleaseManifest};

    use super::*;

    fn build_signed_manifest(
        signer: &ManifestSigner,
        channel: &str,
        version: &str,
        target_os: &str,
        target_arch: &str,
        now: DateTime<Utc>,
        expired: bool,
    ) -> (SignedReleaseManifest, String, u64) {
        let payload = b"workdeck-desktop-signed-installer-payload-v1";
        let digest = sha256_hex(payload);
        let size_bytes = u64::try_from(payload.len()).unwrap();
        let expires_at = if expired {
            now - Duration::minutes(1)
        } else {
            now + Duration::days(7)
        };
        let manifest = ReleaseManifest {
            channel: channel.to_string(),
            version: version.to_string(),
            published_at: now - Duration::hours(1),
            expires_at,
            min_compatible_version: Some("1.0.0".to_string()),
            artifacts: vec![ArtifactEntry {
                target_os: target_os.to_string(),
                target_arch: target_arch.to_string(),
                filename: format!("workdeck-{version}-{target_os}-{target_arch}.tar.gz"),
                sha256_hex: digest.clone(),
                size_bytes,
                android: None,
            }],
        };
        let signed = signer.sign(manifest).unwrap();
        (signed, digest, size_bytes)
    }

    #[test]
    fn valid_signed_manifest_upgrade_succeeds() {
        let signer = ManifestSigner::generate("workdeck-rel-2026").unwrap();
        let now = Utc::now();
        let (signed, digest, size_bytes) = build_signed_manifest(
            &signer,
            "stable",
            "1.1.0",
            current_target_os(),
            current_target_arch(),
            now,
            false,
        );

        let req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: current_target_arch().to_string(),
            current_version: Some("1.0.0".to_string()),
        };

        let result = verify_desktop_release_manifest(&req);
        assert!(result.verified);
        assert!(result.update_available);
        assert_eq!(result.current_version, "1.0.0");
        assert_eq!(result.manifest_version.as_deref(), Some("1.1.0"));
        assert_eq!(result.artifact_sha256.as_deref(), Some(digest.as_str()));
        assert_eq!(result.artifact_size_bytes, Some(size_bytes));
        assert!(result.artifact_url.is_some());
        assert!(result.error.is_none());
    }

    #[test]
    fn valid_signed_manifest_same_version_reports_up_to_date() {
        let signer = ManifestSigner::generate("workdeck-rel-2026").unwrap();
        let now = Utc::now();
        let (signed, _, _) =
            build_signed_manifest(&signer, "stable", "1.0.0", "linux", "x86_64", now, false);

        let req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "x86_64".to_string(),
            current_version: None, // defaults to crate::APP_VERSION ("1.0.0")
        };

        let result = verify_desktop_release_manifest_at(&req, "linux", now);
        assert!(result.verified);
        assert!(!result.update_available);
        assert_eq!(result.current_version, crate::APP_VERSION);
        assert_eq!(result.manifest_version.as_deref(), Some("1.0.0"));
        assert!(result.error.is_none());
    }

    #[test]
    fn downgrade_manifest_is_rejected() {
        let signer = ManifestSigner::generate("workdeck-rel-2026").unwrap();
        let now = Utc::now();
        let payload = b"older-release-bytes";
        let manifest = ReleaseManifest {
            channel: "stable".to_string(),
            version: "0.9.5".to_string(),
            published_at: now - Duration::hours(1),
            expires_at: now + Duration::days(7),
            min_compatible_version: None,
            artifacts: vec![ArtifactEntry {
                target_os: "macos".to_string(),
                target_arch: "aarch64".to_string(),
                filename: "workdeck-0.9.5-macos-aarch64.dmg".to_string(),
                sha256_hex: sha256_hex(payload),
                size_bytes: u64::try_from(payload.len()).unwrap(),
                android: None,
            }],
        };
        let signed = signer.sign(manifest).unwrap();

        let req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "aarch64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };

        let result = verify_desktop_release_manifest_at(&req, "macos", now);
        assert!(!result.verified);
        assert!(!result.update_available);
        assert!(result.manifest_version.is_none());
        assert!(result.artifact_url.is_none());
        assert!(result.artifact_sha256.is_none());
        assert!(result
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("downgrade rejected"));
    }

    #[test]
    fn tampered_signature_and_payload_are_rejected() {
        let signer = ManifestSigner::generate("workdeck-rel-2026").unwrap();
        let now = Utc::now();
        let (mut signed, _, _) =
            build_signed_manifest(&signer, "stable", "1.2.0", "windows", "x86_64", now, false);

        // Tamper with payload after signing.
        signed.manifest.version = "1.2.1".to_string();
        let req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "x86_64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let tampered_payload_res = verify_desktop_release_manifest_at(&req, "windows", now);
        assert!(!tampered_payload_res.verified);
        assert!(tampered_payload_res.artifact_url.is_none());
        assert!(tampered_payload_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("signature verification failed"));

        // Verify with a completely different Ed25519 key.
        let other_signer = ManifestSigner::generate("workdeck-rel-2026").unwrap();
        let (valid_signed, _, _) =
            build_signed_manifest(&signer, "stable", "1.2.0", "windows", "x86_64", now, false);
        let wrong_key_req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&valid_signed).unwrap(),
            verifying_key_hex: other_signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "x86_64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let wrong_key_res = verify_desktop_release_manifest_at(&wrong_key_req, "windows", now);
        assert!(!wrong_key_res.verified);
        assert!(wrong_key_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("signature verification failed"));
    }

    #[test]
    fn mismatched_channel_arch_expired_and_invalid_json_are_rejected() {
        let signer = ManifestSigner::generate("workdeck-rel-2026").unwrap();
        let now = Utc::now();
        let (signed, _, _) =
            build_signed_manifest(&signer, "nightly", "1.3.0", "macos", "aarch64", now, false);

        // Channel mismatch ("nightly" manifest vs pinned "stable" channel).
        let channel_req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "aarch64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let channel_res = verify_desktop_release_manifest_at(&channel_req, "macos", now);
        assert!(!channel_res.verified);
        assert!(channel_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("channel mismatch"));

        // Arch mismatch (manifest only has macos/aarch64, caller requests x86_64).
        let arch_req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "nightly".to_string(),
            expected_arch: "x86_64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let arch_res = verify_desktop_release_manifest_at(&arch_req, "macos", now);
        assert!(!arch_res.verified);
        assert!(arch_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("no signed artifact found"));

        // Expired manifest.
        let (expired_signed, _, _) =
            build_signed_manifest(&signer, "stable", "1.3.0", "macos", "aarch64", now, true);
        let expired_req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&expired_signed).unwrap(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "aarch64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let expired_res = verify_desktop_release_manifest_at(&expired_req, "macos", now);
        assert!(!expired_res.verified);
        assert!(expired_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("expired"));

        // Invalid JSON.
        let bad_json_req = DesktopUpdateCheckRequest {
            manifest_json: "{not valid json".to_string(),
            verifying_key_hex: signer.verifying_key_hex(),
            expected_channel: "stable".to_string(),
            expected_arch: "aarch64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let bad_json_res = verify_desktop_release_manifest_at(&bad_json_req, "macos", now);
        assert!(!bad_json_res.verified);
        assert!(bad_json_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("invalid signed release manifest JSON"));

        // Invalid verifying key hex.
        let bad_key_req = DesktopUpdateCheckRequest {
            manifest_json: serde_json::to_string(&signed).unwrap(),
            verifying_key_hex: "not-hex".to_string(),
            expected_channel: "nightly".to_string(),
            expected_arch: "aarch64".to_string(),
            current_version: Some("1.0.0".to_string()),
        };
        let bad_key_res = verify_desktop_release_manifest_at(&bad_key_req, "macos", now);
        assert!(!bad_key_res.verified);
        assert!(bad_key_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("invalid verifying key"));
    }
}
