// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.mdm

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.workdeck.panelagent.bridge.RustBridge
import org.workdeck.panelagent.protocol.WeirOtaManifest
import org.workdeck.panelagent.protocol.WireJson
import java.security.KeyPairGenerator
import java.security.Signature

class OtaVerifierTest {
    private val sampleApkSha256 = "a".repeat(64)
    private val sampleCertSha256 = "b".repeat(64)

    @Test
    fun verifiesValidEd25519WeirManifestAndRejectsTamperingOrDowngrades() {
        val keyPair = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        // X.509 SPKI encoding for Ed25519 ends with the raw 32-byte public key.
        val spki = keyPair.public.encoded
        val rawPubKeyHex = spki.copyOfRange(spki.size - 32, spki.size).toHex()

        val unsigned = WeirOtaManifest(
            schemaVersion = 1,
            packageName = "org.workdeck.panelagent",
            channel = "stable",
            versionCode = 2L,
            versionName = "0.2.0",
            minSdk = 26,
            artifactUrl = "https://updates.example.com/panelagent-0.2.0.apk",
            sha256Hex = sampleApkSha256,
            signingCertSha256 = sampleCertSha256,
            publishedAtMs = 1_735_000_000_000L,
            signatureHex = "",
        )

        val signer = Signature.getInstance("Ed25519")
        signer.initSign(keyPair.private)
        signer.update(RustBridge.canonicalWeirPayload(unsigned).toByteArray(Charsets.UTF_8))
        val signatureHex = signer.sign().toHex()

        val signed = unsigned.copy(signatureHex = signatureHex)
        val signedJson = WireJson.encodeToString(WeirOtaManifest.serializer(), signed)

        val ok = RustBridge.verifyWeirManifest(
            manifestJson = signedJson,
            trustedPublicKeyHex = rawPubKeyHex,
            expectedPackageName = "org.workdeck.panelagent",
            expectedChannel = "stable",
            currentVersionCode = 1L,
            deviceApiLevel = 34,
            actualApkSha256Hex = sampleApkSha256,
            actualApkCertSha256Hex = sampleCertSha256,
            pinnedCertSha256Hex = sampleCertSha256,
        )
        assertTrue("Valid Ed25519 manifest must pass: ${ok.message}", ok.ok)
        assertEquals("VERIFIED", ok.code)

        // Reject downgrade (versionCode <= currentVersionCode).
        val downgrade = RustBridge.verifyWeirManifest(
            manifestJson = signedJson,
            trustedPublicKeyHex = rawPubKeyHex,
            expectedPackageName = "org.workdeck.panelagent",
            expectedChannel = "stable",
            currentVersionCode = 2L,
            deviceApiLevel = 34,
            actualApkSha256Hex = sampleApkSha256,
            actualApkCertSha256Hex = sampleCertSha256,
            pinnedCertSha256Hex = sampleCertSha256,
        )
        assertFalse(downgrade.ok)
        assertEquals("VERSION_DOWNGRADE_REJECTED", downgrade.code)

        // Reject wrong APK SHA-256.
        val badSha = RustBridge.verifyWeirManifest(
            manifestJson = signedJson,
            trustedPublicKeyHex = rawPubKeyHex,
            expectedPackageName = "org.workdeck.panelagent",
            expectedChannel = "stable",
            currentVersionCode = 1L,
            deviceApiLevel = 34,
            actualApkSha256Hex = "c".repeat(64),
            actualApkCertSha256Hex = sampleCertSha256,
            pinnedCertSha256Hex = sampleCertSha256,
        )
        assertFalse(badSha.ok)
        assertEquals("APK_SHA256_MISMATCH", badSha.code)

        // Reject wrong pinned signing certificate SHA-256.
        val badCert = RustBridge.verifyWeirManifest(
            manifestJson = signedJson,
            trustedPublicKeyHex = rawPubKeyHex,
            expectedPackageName = "org.workdeck.panelagent",
            expectedChannel = "stable",
            currentVersionCode = 1L,
            deviceApiLevel = 34,
            actualApkSha256Hex = sampleApkSha256,
            actualApkCertSha256Hex = sampleCertSha256,
            pinnedCertSha256Hex = "d".repeat(64),
        )
        assertFalse(badCert.ok)
        assertEquals("APK_CERT_PIN_MISMATCH", badCert.code)

        // Reject tampered Ed25519 signature.
        val tamperedJson = WireJson.encodeToString(
            WeirOtaManifest.serializer(),
            signed.copy(signatureHex = "0".repeat(128)),
        )
        val badSig = RustBridge.verifyWeirManifest(
            manifestJson = tamperedJson,
            trustedPublicKeyHex = rawPubKeyHex,
            expectedPackageName = "org.workdeck.panelagent",
            expectedChannel = "stable",
            currentVersionCode = 1L,
            deviceApiLevel = 34,
            actualApkSha256Hex = sampleApkSha256,
            actualApkCertSha256Hex = sampleCertSha256,
            pinnedCertSha256Hex = sampleCertSha256,
        )
        assertFalse(badSig.ok)
        assertEquals("INVALID_ED25519_SIGNATURE", badSig.code)
    }

    private fun ByteArray.toHex(): String = joinToString("") { b ->
        String.format("%02x", b.toInt() and 0xFF)
    }
}
