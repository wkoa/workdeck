// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.mdm

import android.app.PendingIntent
import android.app.admin.DevicePolicyManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import androidx.core.content.pm.PackageInfoCompat
import org.workdeck.panelagent.bridge.ManifestVerificationResult
import org.workdeck.panelagent.bridge.RustBridge
import java.io.File
import java.io.FileInputStream
import java.security.MessageDigest

data class OtaInstallOutcome(
    val ok: Boolean,
    val code: String,
    val message: String,
    val details: Map<String, String> = emptyMap(),
)

/**
 * Clean-room Device Owner MDM controller for dedicated conference panels.
 *
 * Security invariants:
 * - Factory reset / `wipeData` is intentionally NEVER exposed.
 * - Silent APK OTA installation MUST pass Ed25519 Weir manifest signature verification,
 *   APK SHA-256 verification, pinned APK signing certificate SHA-256 verification,
 *   channel check, minSdk check, and strictly monotonic `versionCode` check BEFORE
 *   `PackageInstaller.Session` is ever opened.
 */
class DeviceOwnerManager(private val context: Context) {
    private val appContext = context.applicationContext
    private val dpm: DevicePolicyManager =
        appContext.getSystemService(Context.DEVICE_POLICY_SERVICE) as DevicePolicyManager
    private val adminComponent = PanelDeviceAdminReceiver.componentName(appContext)

    fun isDeviceOwner(): Boolean = runCatching {
        dpm.isDeviceOwnerApp(appContext.packageName)
    }.getOrDefault(false)

    fun isAdminActive(): Boolean = runCatching {
        dpm.isAdminActive(adminComponent)
    }.getOrDefault(false)

    fun isLockTaskPermitted(packageName: String = appContext.packageName): Boolean = runCatching {
        dpm.isLockTaskPermitted(packageName)
    }.getOrDefault(false)

    fun setKioskLockTaskPackages(packages: List<String>): Result<List<String>> {
        if (!isDeviceOwner()) {
            return Result.failure(IllegalStateException("App is not provisioned as Device Owner."))
        }
        val sanitized = packages
            .map { it.trim() }
            .filter { it.isNotEmpty() && PACKAGE_NAME_REGEX.matches(it) }
            .distinct()
        if (sanitized.isEmpty()) {
            return Result.failure(IllegalArgumentException("At least one valid package name is required."))
        }
        return runCatching {
            dpm.setLockTaskPackages(adminComponent, sanitized.toTypedArray())
            Log.i(TAG, "Updated kiosk lock-task allowlist: $sanitized")
            sanitized
        }
    }

    fun safeReboot(reason: String): Result<Unit> {
        if (!isDeviceOwner()) {
            return Result.failure(IllegalStateException("Safe remote reboot requires Device Owner mode."))
        }
        return runCatching {
            Log.w(TAG, "Executing Device Owner safe reboot; reason=$reason")
            dpm.reboot(adminComponent)
        }
    }

    fun currentVersionCode(): Long {
        val pkgInfo = getInstalledPackageInfo() ?: return 0L
        return PackageInfoCompat.getLongVersionCode(pkgInfo)
    }

    fun currentInstalledCertSha256Hex(): String? {
        val pkgInfo = getInstalledPackageInfo() ?: return null
        return extractSingleSignerCertSha256Hex(pkgInfo)
    }

    /**
     * Verifies a staged APK + signed Weir OTA manifest without installing.
     */
    fun verifyStagedApk(
        apkFile: File,
        manifestJson: String,
        trustedPublicKeyHex: String,
        expectedChannel: String,
        pinnedCertSha256Hex: String,
    ): ManifestVerificationResult {
        if (!apkFile.exists() || !apkFile.isFile) {
            return ManifestVerificationResult(
                ok = false,
                code = "APK_NOT_FOUND",
                message = "Staged APK file does not exist.",
            )
        }
        val fileSize = apkFile.length()
        if (fileSize <= 0L || fileSize > MAX_APK_SIZE_BYTES) {
            return ManifestVerificationResult(
                ok = false,
                code = "APK_SIZE_OUT_OF_BOUNDS",
                message = "Staged APK size ($fileSize bytes) is outside allowed limits.",
            )
        }

        val archiveInfo = getArchivePackageInfo(apkFile)
            ?: return ManifestVerificationResult(
                ok = false,
                code = "APK_PARSE_FAILED",
                message = "Unable to inspect staged APK archive metadata or signatures.",
            )

        if (archiveInfo.packageName != appContext.packageName) {
            return ManifestVerificationResult(
                ok = false,
                code = "ARCHIVE_PACKAGE_MISMATCH",
                message = "APK archive package '${archiveInfo.packageName}' does not match '${appContext.packageName}'.",
            )
        }

        val archiveVersionCode = PackageInfoCompat.getLongVersionCode(archiveInfo)
        val installedVersionCode = currentVersionCode()
        if (archiveVersionCode <= installedVersionCode) {
            return ManifestVerificationResult(
                ok = false,
                code = "ARCHIVE_DOWNGRADE_REJECTED",
                message = "APK archive versionCode=$archiveVersionCode must exceed installed=$installedVersionCode.",
            )
        }

        val actualApkCertSha256 = extractSingleSignerCertSha256Hex(archiveInfo)
            ?: return ManifestVerificationResult(
                ok = false,
                code = "APK_SIGNER_EXTRACTION_FAILED",
                message = "APK must contain exactly one valid signing certificate.",
            )

        val actualApkSha256 = computeFileSha256Hex(apkFile)

        val verification = RustBridge.verifyWeirManifest(
            manifestJson = manifestJson,
            trustedPublicKeyHex = trustedPublicKeyHex,
            expectedPackageName = appContext.packageName,
            expectedChannel = expectedChannel,
            currentVersionCode = installedVersionCode,
            deviceApiLevel = Build.VERSION.SDK_INT,
            actualApkSha256Hex = actualApkSha256,
            actualApkCertSha256Hex = actualApkCertSha256,
            pinnedCertSha256Hex = pinnedCertSha256Hex,
        )

        if (verification.ok && verification.versionCode != archiveVersionCode) {
            return ManifestVerificationResult(
                ok = false,
                code = "ARCHIVE_MANIFEST_VERSION_MISMATCH",
                message = "APK archive versionCode=$archiveVersionCode does not match manifest versionCode=${verification.versionCode}.",
                verifier = verification.verifier,
            )
        }

        return verification
    }

    /**
     * Performs silent verified APK OTA installation via PackageInstaller.Session ONLY AFTER
     * all cryptographic and policy checks pass.
     */
    fun installVerifiedApk(
        actionId: String,
        apkFile: File,
        manifestJson: String,
        trustedPublicKeyHex: String,
        expectedChannel: String,
        pinnedCertSha256Hex: String,
    ): OtaInstallOutcome {
        val verification = verifyStagedApk(
            apkFile = apkFile,
            manifestJson = manifestJson,
            trustedPublicKeyHex = trustedPublicKeyHex,
            expectedChannel = expectedChannel,
            pinnedCertSha256Hex = pinnedCertSha256Hex,
        )
        if (!verification.ok) {
            return OtaInstallOutcome(
                ok = false,
                code = verification.code,
                message = verification.message,
                details = mapOf("verifier" to verification.verifier),
            )
        }

        if (!isDeviceOwner()) {
            return OtaInstallOutcome(
                ok = false,
                code = "DEVICE_OWNER_REQUIRED",
                message = "Silent OTA installation requires Device Owner provisioning.",
                details = mapOf(
                    "verified" to "true",
                    "verifier" to verification.verifier,
                ),
            )
        }

        val packageInstaller = appContext.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(appContext.packageName)
            setSize(apkFile.length())
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            }
        }

        var session: PackageInstaller.Session? = null
        return try {
            val sessionId = packageInstaller.createSession(params)
            session = packageInstaller.openSession(sessionId)
            session.openWrite("workdeck_verified_ota.apk", 0L, apkFile.length()).use { out ->
                FileInputStream(apkFile).use { input ->
                    val buf = ByteArray(DEFAULT_COPY_BUFFER_BYTES)
                    while (true) {
                        val read = input.read(buf)
                        if (read <= 0) break
                        out.write(buf, 0, read)
                    }
                }
                session.fsync(out)
            }

            val callbackIntent = Intent(appContext, OtaInstallResultReceiver::class.java).apply {
                setPackage(appContext.packageName)
                action = OtaInstallResultReceiver.ACTION_INSTALL_RESULT
                putExtra(OtaInstallResultReceiver.EXTRA_ACTION_ID, actionId)
            }
            val pendingFlags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val pendingIntent = PendingIntent.getBroadcast(
                appContext,
                sessionId,
                callbackIntent,
                pendingFlags,
            )

            session.commit(pendingIntent.intentSender)
            Log.i(
                TAG,
                "Committed verified PackageInstaller session=$sessionId versionCode=${verification.versionCode}",
            )
            OtaInstallOutcome(
                ok = true,
                code = "INSTALL_COMMITTED",
                message = "Verified OTA session committed to PackageInstaller.",
                details = mapOf(
                    "session_id" to sessionId.toString(),
                    "version_code" to (verification.versionCode?.toString() ?: ""),
                    "version_name" to (verification.versionName ?: ""),
                    "sha256_hex" to (verification.sha256Hex ?: ""),
                    "verifier" to verification.verifier,
                ),
            )
        } catch (err: Exception) {
            runCatching { session?.abandon() }
            Log.e(TAG, "PackageInstaller commit failed", err)
            OtaInstallOutcome(
                ok = false,
                code = "PACKAGE_INSTALLER_ERROR",
                message = "PackageInstaller failed: ${err.message}",
            )
        } finally {
            runCatching { session?.close() }
        }
    }

    @Suppress("DEPRECATION")
    private fun getInstalledPackageInfo(): PackageInfo? = runCatching {
        val pm = appContext.packageManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(
                appContext.packageName,
                PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong()),
            )
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            pm.getPackageInfo(appContext.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        } else {
            pm.getPackageInfo(appContext.packageName, PackageManager.GET_SIGNATURES)
        }
    }.getOrNull()

    @Suppress("DEPRECATION")
    private fun getArchivePackageInfo(apkFile: File): PackageInfo? = runCatching {
        val pm = appContext.packageManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageArchiveInfo(
                apkFile.absolutePath,
                PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong()),
            )
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            pm.getPackageArchiveInfo(apkFile.absolutePath, PackageManager.GET_SIGNING_CERTIFICATES)
        } else {
            pm.getPackageArchiveInfo(apkFile.absolutePath, PackageManager.GET_SIGNATURES)
        }
    }.getOrNull()

    @Suppress("DEPRECATION")
    private fun extractSingleSignerCertSha256Hex(pkgInfo: PackageInfo): String? {
        val certBytes: ByteArray = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val signingInfo = pkgInfo.signingInfo ?: return null
            if (signingInfo.hasMultipleSigners()) {
                val signers = signingInfo.apkContentsSigners
                if (signers == null || signers.size != 1) return null
                signers[0].toByteArray()
            } else {
                val history = signingInfo.signingCertificateHistory
                if (history == null || history.isEmpty()) return null
                history[0].toByteArray()
            }
        } else {
            val sigs = pkgInfo.signatures
            if (sigs == null || sigs.size != 1) return null
            sigs[0].toByteArray()
        }
        val digest = MessageDigest.getInstance("SHA-256").digest(certBytes)
        return digest.toLowerHex()
    }

    private fun computeFileSha256Hex(file: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        FileInputStream(file).use { input ->
            val buf = ByteArray(DEFAULT_COPY_BUFFER_BYTES)
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                md.update(buf, 0, read)
            }
        }
        return md.digest().toLowerHex()
    }

    companion object {
        private const val TAG = "WorkdeckDeviceOwner"
        private const val MAX_APK_SIZE_BYTES = 256L * 1024L * 1024L // 256 MiB cap
        private const val DEFAULT_COPY_BUFFER_BYTES = 64 * 1024
        private val PACKAGE_NAME_REGEX = Regex("^[a-zA-Z][a-zA-Z0-9_]*(\\.[a-zA-Z][a-zA-Z0-9_]*)+$")

        private fun ByteArray.toLowerHex(): String {
            val chars = CharArray(size * 2)
            val alphabet = "0123456789abcdef"
            for (i in indices) {
                val v = this[i].toInt() and 0xFF
                chars[i * 2] = alphabet[v ushr 4]
                chars[i * 2 + 1] = alphabet[v and 0x0F]
            }
            return String(chars)
        }
    }
}
