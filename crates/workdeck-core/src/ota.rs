//! Android APK OTA release manifest signing and verification powered by `weir-manifest`
//! and RFC 5737 split-tunnel diagnostics powered by `weir-policy`.

use std::collections::BTreeMap;

use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use weir_manifest::{
    sha256_hex, AndroidApkMetadata, AndroidUpgradeContext, ArtifactEntry, ManifestSigner,
    ManifestVerifier, ReleaseManifest, SemVer, SignedReleaseManifest, VerifiedAndroidUpgrade,
};
use weir_policy::SplitPolicy;

use crate::error::WorkdeckError;

/// Default signing key identifier for the ephemeral Workdeck demo OTA authority.
pub const DEMO_OTA_KEY_ID: &str = "workdeck-ota-2026";

/// Canonical clean-room Android package name for the Workdeck conference panel agent.
pub const DEMO_ANDROID_PACKAGE: &str = "org.workdeck.panelagent";

/// Default Android ABI targeted by the demo OTA manifest.
pub const DEMO_ANDROID_ARCH: &str = "arm64-v8a";

/// Default OTA update channel pinned by Workdeck panels.
pub const DEMO_ANDROID_CHANNEL: &str = "stable";

/// Default semantic version of the signed demo Android OTA release.
pub const DEMO_OTA_VERSION: &str = "2.0.4";

/// Default monotonic Android `versionCode` of the signed demo OTA release.
pub const DEMO_OTA_VERSION_CODE: u64 = 204;

/// Default minimum Android API level of the signed demo OTA release (Android 8.0+).
pub const DEMO_OTA_MIN_SDK: u32 = 26;

/// Structured report returned by OTA verification actions and REST endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtaVerifyReport {
    /// Whether the manifest passed all cryptographic, channel, downgrade, SDK, and cert pin checks.
    pub valid: bool,
    /// Stable machine-readable verification code (`"verified"` on success).
    pub code: String,
    /// Signing key identifier declared in the submitted manifest.
    pub key_id: String,
    /// Verified Android application ID, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    /// Verified semantic version string, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Verified monotonic Android `versionCode`, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_code: Option<u64>,
    /// Verified `min_sdk`, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_sdk: Option<u32>,
    /// Verified release channel, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Verified pinned APK release signing certificate SHA-256 fingerprint, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_cert_sha256: Option<String>,
    /// Verified artifact filename, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    /// Verified artifact SHA-256 hex digest, when valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256_hex: Option<String>,
    /// Human-readable verification failure reason, when `valid == false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Ephemeral Ed25519 OTA authority used for local demos, tests, and server-side verification.
///
/// The private Ed25519 seed inside [`ManifestSigner`] is zeroized on drop and never exposed
/// over HTTP or WebSocket APIs.
#[derive(Debug)]
pub struct DemoOtaAuthority {
    signer: ManifestSigner,
    verifier: ManifestVerifier,
    pinned_signing_cert_sha256: String,
    demo_apk_bytes: Vec<u8>,
}

impl DemoOtaAuthority {
    /// Generates a fresh ephemeral Ed25519 OTA signer and matching pinned [`ManifestVerifier`].
    pub fn new() -> Result<Self, WorkdeckError> {
        let signer = ManifestSigner::generate(DEMO_OTA_KEY_ID)?;
        let mut pinned = BTreeMap::new();
        pinned.insert(signer.key_id().to_string(), signer.verifying_key_hex());
        let verifier = ManifestVerifier::from_pinned_keys_hex(&pinned)?;
        let pinned_signing_cert_sha256 =
            sha256_hex(b"workdeck-rfc2606-demo-android-release-cert-v1");
        let demo_apk_bytes =
            b"workdeck-panelagent-2.0.4-arm64-v8a-clean-room-demo-apk-payload".to_vec();
        Ok(Self {
            signer,
            verifier,
            pinned_signing_cert_sha256,
            demo_apk_bytes,
        })
    }

    /// Returns the signing key identifier (`"workdeck-ota-2026"`).
    pub fn key_id(&self) -> &str {
        self.signer.key_id()
    }

    /// Returns the lowercase 64-char hex Ed25519 public verifying key.
    pub fn verifying_key_hex(&self) -> String {
        self.signer.verifying_key_hex()
    }

    /// Returns the pinned 64-char lowercase hex SHA-256 fingerprint of the demo APK signing cert.
    pub fn pinned_signing_cert_sha256(&self) -> &str {
        &self.pinned_signing_cert_sha256
    }

    /// Returns the underlying [`ManifestVerifier`].
    pub fn verifier(&self) -> &ManifestVerifier {
        &self.verifier
    }

    /// Signs a fresh valid RFC 2606 demo Android APK release manifest (`org.workdeck.panelagent`,
    /// `version: 2.0.4`, `version_code: 204`, `min_sdk: 26`, pinned `signing_cert_sha256`).
    pub fn demo_manifest(&self) -> Result<SignedReleaseManifest, WorkdeckError> {
        self.sign_android_manifest(
            DEMO_ANDROID_CHANNEL,
            DEMO_OTA_VERSION,
            DEMO_OTA_VERSION_CODE,
            DEMO_OTA_MIN_SDK,
            &self.pinned_signing_cert_sha256,
        )
    }

    /// Signs an Android APK release manifest with custom version/channel/cert metadata.
    ///
    /// Primarily useful for negative-path testing (such as `versionCode` downgrades or
    /// mismatched signing certificate fingerprints).
    pub fn sign_android_manifest(
        &self,
        channel: &str,
        version: &str,
        version_code: u64,
        min_sdk: u32,
        signing_cert_sha256: &str,
    ) -> Result<SignedReleaseManifest, WorkdeckError> {
        let now = Utc::now();
        let size_bytes = u64::try_from(self.demo_apk_bytes.len())
            .map_err(|_| WorkdeckError::Internal("demo APK size overflow".into()))?;
        let manifest = ReleaseManifest {
            channel: channel.to_string(),
            version: version.to_string(),
            published_at: now - Duration::minutes(1),
            expires_at: now + Duration::days(7),
            min_compatible_version: Some("2.0.0".into()),
            artifacts: vec![ArtifactEntry {
                target_os: "android".into(),
                target_arch: DEMO_ANDROID_ARCH.into(),
                filename: format!("workdeck-panelagent-{version}-{DEMO_ANDROID_ARCH}.apk"),
                sha256_hex: sha256_hex(&self.demo_apk_bytes),
                size_bytes,
                android: Some(AndroidApkMetadata {
                    package_name: DEMO_ANDROID_PACKAGE.into(),
                    version_code,
                    min_sdk,
                    signing_cert_sha256: signing_cert_sha256.to_string(),
                }),
            }],
        };
        Ok(self.signer.sign(manifest)?)
    }

    /// Verifies a [`SignedReleaseManifest`] against explicit [`AndroidUpgradeContext`] pins.
    pub fn verify_with_context(
        &self,
        signed: &SignedReleaseManifest,
        ctx: &AndroidUpgradeContext,
    ) -> Result<VerifiedAndroidUpgrade, WorkdeckError> {
        Ok(self
            .verifier
            .verify_android_upgrade(signed, ctx, Utc::now())?)
    }

    /// Verifies a [`SignedReleaseManifest`] for the Workdeck Android panel package and returns
    /// a structured [`OtaVerifyReport`].
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_manifest(
        &self,
        signed: &SignedReleaseManifest,
        current_version: SemVer,
        current_version_code: u64,
        device_sdk: u32,
        expected_channel: &str,
        expected_package_override: Option<&str>,
        pinned_cert_override: Option<&str>,
    ) -> OtaVerifyReport {
        let ctx = AndroidUpgradeContext {
            expected_channel: expected_channel.to_string(),
            target_arch: DEMO_ANDROID_ARCH.to_string(),
            expected_package_name: expected_package_override
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(DEMO_ANDROID_PACKAGE)
                .to_string(),
            pinned_signing_cert_sha256: pinned_cert_override
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&self.pinned_signing_cert_sha256)
                .to_string(),
            current_version,
            current_version_code,
            device_sdk,
        };

        match self
            .verifier
            .verify_android_upgrade(signed, &ctx, Utc::now())
        {
            Ok(verified) => OtaVerifyReport {
                valid: true,
                code: "verified".into(),
                key_id: signed.key_id.clone(),
                package_name: Some(verified.android.package_name),
                version: Some(verified.version.to_string()),
                version_code: Some(verified.android.version_code),
                min_sdk: Some(verified.android.min_sdk),
                channel: Some(signed.manifest.channel.clone()),
                signing_cert_sha256: Some(verified.android.signing_cert_sha256),
                filename: Some(verified.artifact.filename),
                artifact_sha256_hex: Some(verified.artifact.sha256_hex),
                error: None,
            },
            Err(err) => OtaVerifyReport {
                valid: false,
                code: manifest_error_code(&err).into(),
                key_id: signed.key_id.clone(),
                package_name: None,
                version: None,
                version_code: None,
                min_sdk: None,
                channel: Some(signed.manifest.channel.clone()),
                signing_cert_sha256: None,
                filename: None,
                artifact_sha256_hex: None,
                error: Some(err.to_string()),
            },
        }
    }
}

/// Builds a validated clean-room RFC 5737 / RFC 2606 split-tunnel policy used by casting
/// and panel network diagnostics (zero RFC 1918 private IPs).
pub fn demo_split_policy() -> Result<SplitPolicy, WorkdeckError> {
    let json = r#"{
        "allowed_prefixes": ["198.51.100.0/24", "203.0.113.0/24"],
        "tunnel_pool": "192.0.2.0/24",
        "probe_host": "verify.example.com",
        "probe_port": 443
    }"#;
    let policy: SplitPolicy =
        serde_json::from_str(json).map_err(|err| WorkdeckError::Internal(err.to_string()))?;
    policy.validate()?;
    Ok(policy)
}

/// Parses a panel `app_version` string into a strict [`SemVer`], falling back to `2.0.0`
/// for non-three-part development labels (e.g. `"0.1.0-debug"`).
pub fn parse_panel_semver(raw: &str) -> SemVer {
    let base = raw.split('-').next().unwrap_or(raw);
    SemVer::parse(base).unwrap_or(SemVer::new(2, 0, 0))
}

fn manifest_error_code(err: &weir_manifest::ManifestError) -> &'static str {
    use weir_manifest::ManifestError;
    match err {
        ManifestError::UnknownKeyId(_) => "unknown_key_id",
        ManifestError::RevokedKeyId(_) => "revoked_key_id",
        ManifestError::InvalidSignature(_) => "invalid_signature",
        ManifestError::ManifestExpired { .. } => "manifest_expired",
        ManifestError::ManifestNotYetValid { .. } => "manifest_not_yet_valid",
        ManifestError::ChannelMismatch { .. } => "channel_mismatch",
        ManifestError::DowngradeRejected { .. } => "semver_downgrade_rejected",
        ManifestError::BelowMinimumCompatibleVersion { .. } => "below_min_compatible_version",
        ManifestError::AndroidPackageMismatch { .. } => "android_package_mismatch",
        ManifestError::AndroidVersionCodeDowngrade { .. } => "android_version_code_downgrade",
        ManifestError::AndroidSigningCertMismatch { .. } => "android_signing_cert_mismatch",
        ManifestError::AndroidArtifactNotFound { .. } => "android_artifact_not_found",
        ManifestError::AndroidSdkUnsupported { .. } => "android_sdk_unsupported",
        ManifestError::MissingAndroidMetadata { .. } => "missing_android_metadata",
        _ => "invalid_manifest",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_valid_manifest_and_blocks_downgrade_and_cert_mismatch(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let authority = DemoOtaAuthority::new()?;
        let valid = authority.demo_manifest()?;
        let ok_report = authority.evaluate_manifest(
            &valid,
            SemVer::new(2, 0, 0),
            200,
            34,
            "stable",
            None,
            None,
        );
        assert!(ok_report.valid);
        assert_eq!(ok_report.version_code, Some(204));
        assert_eq!(
            ok_report.package_name.as_deref(),
            Some(DEMO_ANDROID_PACKAGE)
        );

        // VersionCode downgrade must fail closed.
        let downgrade = authority.evaluate_manifest(
            &valid,
            SemVer::new(2, 0, 0),
            205,
            34,
            "stable",
            None,
            None,
        );
        assert!(!downgrade.valid);
        assert_eq!(downgrade.code, "android_version_code_downgrade");

        // Signing cert mismatch must fail closed.
        let wrong_cert = sha256_hex(b"attacker-cert");
        let cert_fail = authority.evaluate_manifest(
            &valid,
            SemVer::new(2, 0, 0),
            200,
            34,
            "stable",
            None,
            Some(&wrong_cert),
        );
        assert!(!cert_fail.valid);
        assert_eq!(cert_fail.code, "android_signing_cert_mismatch");

        let policy = demo_split_policy()?;
        assert_eq!(policy.probe_host, "verify.example.com");
        Ok(())
    }
}
