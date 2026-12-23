// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.bridge

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import org.workdeck.panelagent.BuildConfig
import org.workdeck.panelagent.protocol.WeirOtaManifest
import org.workdeck.panelagent.protocol.WireJson
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.NoSuchAlgorithmException
import java.security.Signature
import java.security.spec.X509EncodedKeySpec

@Serializable
data class ManifestVerificationResult(
    @SerialName("ok") val ok: Boolean,
    @SerialName("code") val code: String,
    @SerialName("message") val message: String,
    @SerialName("version_code") val versionCode: Long? = null,
    @SerialName("version_name") val versionName: String? = null,
    @SerialName("sha256_hex") val sha256Hex: String? = null,
    @SerialName("verifier") val verifier: String = "kotlin-jca-fallback",
)

/**
 * Optional JNI bridge to the Rust `workdeck-android-core` crate (`libworkdeck_android_core.so`).
 *
 * When the native `.so` is built via `cargo-ndk` and bundled under `app/src/main/jniLibs/`,
 * all cryptographic manifest verification calls delegate directly to the Rust `weir-manifest`
 * implementation. During pure-JVM/Gradle development before native `.so` artifacts are built,
 * the bridge falls back cleanly to a fail-closed Kotlin/JCA Ed25519 verifier.
 */
object RustBridge {
    private const val NATIVE_LIB_NAME = "workdeck_android_core"

    // RFC 8410 SubjectPublicKeyInfo prefix for a 32-byte raw Ed25519 public key.
    private val ED25519_SPKI_PREFIX = byteArrayOf(
        0x30, 0x2A, 0x30, 0x05, 0x06, 0x03, 0x2B, 0x65, 0x70, 0x03, 0x21, 0x00,
    )

    @Volatile
    var isNativeLoaded: Boolean = false
        private set

    init {
        isNativeLoaded = try {
            System.loadLibrary(NATIVE_LIB_NAME)
            true
        } catch (_: UnsatisfiedLinkError) {
            false
        } catch (_: SecurityException) {
            false
        }
    }

    @JvmStatic
    private external fun nativeCoreVersion(): String

    @JvmStatic
    private external fun nativeVerifyWeirManifest(
        manifestJson: String,
        trustedPublicKeyHex: String,
        expectedPackageName: String,
        expectedChannel: String,
        currentVersionCode: Long,
        deviceApiLevel: Int,
        actualApkSha256Hex: String,
        actualApkCertSha256Hex: String,
    ): String

    @JvmStatic
    private external fun nativeCheckConsentWindow(
        sessionId: String,
        approvedSessionId: String,
        expiresAtMs: Long,
        nowEpochMs: Long,
    ): Boolean

    fun coreVersion(): String {
        if (isNativeLoaded) {
            return runCatching { nativeCoreVersion() }.getOrElse { "native-error" }
        }
        return "kotlin-fallback-${BuildConfig.VERSION_NAME}"
    }

    fun checkConsentWindow(
        sessionId: String,
        approvedSessionId: String?,
        expiresAtMs: Long,
        nowEpochMs: Long,
    ): Boolean {
        if (approvedSessionId.isNullOrBlank()) return false
        if (isNativeLoaded) {
            return runCatching {
                nativeCheckConsentWindow(sessionId, approvedSessionId, expiresAtMs, nowEpochMs)
            }.getOrDefault(false)
        }
        return sessionId == approvedSessionId && nowEpochMs < expiresAtMs
    }

    /**
     * Verifies a signed Weir OTA manifest against the pinned Ed25519 public key, channel,
     * monotonic versionCode, minSdk, APK SHA-256 digest, and pinned APK signing certificate.
     *
     * Always fails closed if any check fails or if cryptographic Ed25519 verification is unavailable.
     */
    fun verifyWeirManifest(
        manifestJson: String,
        trustedPublicKeyHex: String,
        expectedPackageName: String,
        expectedChannel: String,
        currentVersionCode: Long,
        deviceApiLevel: Int,
        actualApkSha256Hex: String,
        actualApkCertSha256Hex: String,
        pinnedCertSha256Hex: String,
    ): ManifestVerificationResult {
        if (trustedPublicKeyHex.isBlank()) {
            return ManifestVerificationResult(
                ok = false,
                code = "MISSING_TRUSTED_PUBLIC_KEY",
                message = "Trusted Ed25519 OTA public key is not configured.",
            )
        }
        if (pinnedCertSha256Hex.isBlank()) {
            return ManifestVerificationResult(
                ok = false,
                code = "MISSING_PINNED_APK_CERT",
                message = "Pinned APK signing certificate SHA-256 is not configured.",
            )
        }
        if (!constantTimeHexEquals(actualApkCertSha256Hex, pinnedCertSha256Hex)) {
            return ManifestVerificationResult(
                ok = false,
                code = "APK_CERT_PIN_MISMATCH",
                message = "Downloaded APK signing certificate does not match pinned SHA-256.",
            )
        }

        if (isNativeLoaded) {
            return runCatching {
                val raw = nativeVerifyWeirManifest(
                    manifestJson = manifestJson,
                    trustedPublicKeyHex = trustedPublicKeyHex,
                    expectedPackageName = expectedPackageName,
                    expectedChannel = expectedChannel,
                    currentVersionCode = currentVersionCode,
                    deviceApiLevel = deviceApiLevel,
                    actualApkSha256Hex = actualApkSha256Hex,
                    actualApkCertSha256Hex = actualApkCertSha256Hex,
                )
                WireJson.decodeFromString(ManifestVerificationResult.serializer(), raw)
                    .copy(verifier = "rust-weir-manifest")
            }.getOrElse { err ->
                ManifestVerificationResult(
                    ok = false,
                    code = "NATIVE_VERIFIER_ERROR",
                    message = "Native weir-manifest verifier error: ${err.message}",
                    verifier = "rust-weir-manifest",
                )
            }
        }

        return verifyWeirManifestKotlinFallback(
            manifestJson = manifestJson,
            trustedPublicKeyHex = trustedPublicKeyHex,
            expectedPackageName = expectedPackageName,
            expectedChannel = expectedChannel,
            currentVersionCode = currentVersionCode,
            deviceApiLevel = deviceApiLevel,
            actualApkSha256Hex = actualApkSha256Hex,
            actualApkCertSha256Hex = actualApkCertSha256Hex,
        )
    }

    internal fun verifyWeirManifestKotlinFallback(
        manifestJson: String,
        trustedPublicKeyHex: String,
        expectedPackageName: String,
        expectedChannel: String,
        currentVersionCode: Long,
        deviceApiLevel: Int,
        actualApkSha256Hex: String,
        actualApkCertSha256Hex: String,
    ): ManifestVerificationResult {
        val manifest = runCatching {
            WireJson.decodeFromString(WeirOtaManifest.serializer(), manifestJson)
        }.getOrElse { err ->
            return ManifestVerificationResult(
                ok = false,
                code = "INVALID_MANIFEST_JSON",
                message = "Failed to parse Weir OTA manifest JSON: ${err.message}",
            )
        }

        if (manifest.schemaVersion != 1) {
            return ManifestVerificationResult(
                ok = false,
                code = "UNSUPPORTED_SCHEMA_VERSION",
                message = "Unsupported Weir manifest schema_version=${manifest.schemaVersion}.",
            )
        }
        if (manifest.packageName != expectedPackageName) {
            return ManifestVerificationResult(
                ok = false,
                code = "PACKAGE_NAME_MISMATCH",
                message = "Manifest package '${manifest.packageName}' != '$expectedPackageName'.",
            )
        }
        if (manifest.channel != expectedChannel) {
            return ManifestVerificationResult(
                ok = false,
                code = "CHANNEL_MISMATCH",
                message = "Manifest channel '${manifest.channel}' != '$expectedChannel'.",
            )
        }
        if (manifest.versionCode <= currentVersionCode) {
            return ManifestVerificationResult(
                ok = false,
                code = "VERSION_DOWNGRADE_REJECTED",
                message = "Manifest version_code=${manifest.versionCode} must exceed current=$currentVersionCode.",
            )
        }
        if (manifest.minSdk > deviceApiLevel) {
            return ManifestVerificationResult(
                ok = false,
                code = "MIN_SDK_UNSUPPORTED",
                message = "Manifest min_sdk=${manifest.minSdk} exceeds device API=$deviceApiLevel.",
            )
        }
        if (!constantTimeHexEquals(manifest.sha256Hex, actualApkSha256Hex)) {
            return ManifestVerificationResult(
                ok = false,
                code = "APK_SHA256_MISMATCH",
                message = "Downloaded APK SHA-256 digest does not match signed manifest.",
            )
        }
        if (!constantTimeHexEquals(manifest.signingCertSha256, actualApkCertSha256Hex)) {
            return ManifestVerificationResult(
                ok = false,
                code = "MANIFEST_CERT_MISMATCH",
                message = "Downloaded APK signing cert SHA-256 does not match signed manifest.",
            )
        }

        val pubKeyBytes = decodeHex(trustedPublicKeyHex)
        if (pubKeyBytes == null || pubKeyBytes.size != 32) {
            return ManifestVerificationResult(
                ok = false,
                code = "INVALID_PUBLIC_KEY_FORMAT",
                message = "Trusted Ed25519 public key must be 32 bytes (64 hex chars).",
            )
        }
        val sigBytes = decodeHex(manifest.signatureHex)
        if (sigBytes == null || sigBytes.size != 64) {
            return ManifestVerificationResult(
                ok = false,
                code = "INVALID_SIGNATURE_FORMAT",
                message = "Manifest Ed25519 signature must be 64 bytes (128 hex chars).",
            )
        }

        val canonicalBytes = canonicalWeirPayload(manifest).toByteArray(Charsets.UTF_8)
        val signatureValid = try {
            val spki = ByteArray(ED25519_SPKI_PREFIX.size + pubKeyBytes.size)
            System.arraycopy(ED25519_SPKI_PREFIX, 0, spki, 0, ED25519_SPKI_PREFIX.size)
            System.arraycopy(pubKeyBytes, 0, spki, ED25519_SPKI_PREFIX.size, pubKeyBytes.size)
            val publicKey = KeyFactory.getInstance("Ed25519").generatePublic(X509EncodedKeySpec(spki))
            val verifier = Signature.getInstance("Ed25519")
            verifier.initVerify(publicKey)
            verifier.update(canonicalBytes)
            verifier.verify(sigBytes)
        } catch (_: NoSuchAlgorithmException) {
            return ManifestVerificationResult(
                ok = false,
                code = "ED25519_VERIFIER_UNAVAILABLE",
                message = "Platform JCA Ed25519 unavailable and libworkdeck_android_core.so not bundled; refusing unverified OTA.",
            )
        } catch (err: Exception) {
            return ManifestVerificationResult(
                ok = false,
                code = "SIGNATURE_VERIFICATION_ERROR",
                message = "Ed25519 verification error: ${err.message}",
            )
        }

        if (!signatureValid) {
            return ManifestVerificationResult(
                ok = false,
                code = "INVALID_ED25519_SIGNATURE",
                message = "Weir manifest Ed25519 signature verification failed.",
            )
        }

        return ManifestVerificationResult(
            ok = true,
            code = "VERIFIED",
            message = "Weir manifest Ed25519 signature, SHA-256, cert pin, and monotonic versionCode verified.",
            versionCode = manifest.versionCode,
            versionName = manifest.versionName,
            sha256Hex = manifest.sha256Hex.lowercase(),
            verifier = "kotlin-jca-ed25519",
        )
    }

    /**
     * Deterministic UTF-8 canonical payload signed by the Ed25519 OTA release key.
     */
    fun canonicalWeirPayload(manifest: WeirOtaManifest): String = buildString {
        append("weir-manifest-v1\n")
        append("package_name=").append(manifest.packageName).append('\n')
        append("channel=").append(manifest.channel).append('\n')
        append("version_code=").append(manifest.versionCode).append('\n')
        append("version_name=").append(manifest.versionName).append('\n')
        append("min_sdk=").append(manifest.minSdk).append('\n')
        append("sha256_hex=").append(manifest.sha256Hex.lowercase()).append('\n')
        append("signing_cert_sha256=").append(manifest.signingCertSha256.lowercase()).append('\n')
        append("published_at_ms=").append(manifest.publishedAtMs).append('\n')
    }

    internal fun constantTimeHexEquals(a: String, b: String): Boolean {
        val bytesA = decodeHex(a) ?: return false
        val bytesB = decodeHex(b) ?: return false
        return MessageDigest.isEqual(bytesA, bytesB)
    }

    internal fun decodeHex(input: String): ByteArray? {
        val clean = input.trim().removePrefix("0x").removePrefix("0X").replace(":", "")
        if (clean.isEmpty() || clean.length % 2 != 0) return null
        val out = ByteArray(clean.length / 2)
        for (i in out.indices) {
            val hi = Character.digit(clean[i * 2], 16)
            val lo = Character.digit(clean[i * 2 + 1], 16)
            if (hi < 0 || lo < 0) return null
            out[i] = ((hi shl 4) or lo).toByte()
        }
        return out
    }
}
