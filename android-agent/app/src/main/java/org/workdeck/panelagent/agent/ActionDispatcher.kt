// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import okhttp3.OkHttpClient
import okhttp3.Request
import org.workdeck.panelagent.BuildConfig
import org.workdeck.panelagent.bridge.RustBridge
import org.workdeck.panelagent.capture.CastReceiverActivity
import org.workdeck.panelagent.mdm.DeviceOwnerManager
import org.workdeck.panelagent.protocol.ActionRequest
import org.workdeck.panelagent.protocol.ActionResult
import org.workdeck.panelagent.protocol.ActionStatus
import org.workdeck.panelagent.protocol.CastReceiverMode
import org.workdeck.panelagent.protocol.CastStateReport
import org.workdeck.panelagent.ui.MainActivity
import java.io.File
import java.io.FileOutputStream

/**
 * Executes allowlisted remote operations received over `/ws/agent/{panel_id}` and returns
 * structured `ActionResult` envelopes.
 */
class ActionDispatcher(
    private val context: Context,
    private val configStore: AgentConfigStore,
    private val deviceOwnerManager: DeviceOwnerManager,
    private val telemetryCollector: TelemetryCollector,
    private val httpClient: OkHttpClient,
    private val onRestartRequested: () -> Unit,
) {
    private val appContext = context.applicationContext

    fun dispatch(request: ActionRequest): ActionResult {
        val now = System.currentTimeMillis()
        return when (val verdict = ActionPolicy.evaluate(request.command)) {
            is ActionPolicyVerdict.HardDenied -> ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.DENIED,
                code = "HARD_DENIED_POLICY",
                message = verdict.reason,
                completedAtMs = now,
            )

            is ActionPolicyVerdict.NotAllowlisted -> ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.DENIED,
                code = "COMMAND_NOT_ALLOWLISTED",
                message = "Command '${request.command}' is not in the panel agent allowlist.",
                completedAtMs = now,
            )

            is ActionPolicyVerdict.Allowed -> executeAllowed(request, verdict.command)
        }
    }

    private fun executeAllowed(request: ActionRequest, command: String): ActionResult {
        return when (command) {
            ActionPolicy.CMD_HEALTH_INSPECT -> handleHealthInspect(request)
            ActionPolicy.CMD_CASTING_DIAGNOSE -> handleCastingDiagnose(request)
            ActionPolicy.CMD_CACHE_CLEAR -> handleCacheClear(request)
            ActionPolicy.CMD_APP_RESTART -> handleAppRestart(request)
            ActionPolicy.CMD_OTA_VERIFY -> handleOtaAction(request, install = false)
            ActionPolicy.CMD_OTA_INSTALL -> handleOtaAction(request, install = true)
            ActionPolicy.CMD_DEVICE_REBOOT -> handleDeviceReboot(request)
            ActionPolicy.CMD_CAST_START -> handleCastStart(request)
            ActionPolicy.CMD_CAST_STOP -> handleCastStop(request)
            else -> ActionResult(
                actionId = request.actionId,
                command = command,
                status = ActionStatus.UNSUPPORTED,
                code = "UNIMPLEMENTED",
                message = "Unhandled allowlisted command '$command'.",
                completedAtMs = System.currentTimeMillis(),
            )
        }
    }

    private fun handleHealthInspect(request: ActionRequest): ActionResult {
        val caps = telemetryCollector.collectCapabilities()
        val tel = telemetryCollector.collectTelemetry()
        val config = configStore.load()
        return ActionResult(
            actionId = request.actionId,
            command = request.command,
            status = ActionStatus.SUCCEEDED,
            code = "OK",
            message = "Panel health inspection succeeded.",
            details = mapOf(
                "panel_id" to config.panelId,
                "endpoint_uri" to config.endpointUri,
                "room_name" to config.roomName,
                "model" to Build.MODEL,
                "android_api_level" to Build.VERSION.SDK_INT.toString(),
                "app_version" to BuildConfig.VERSION_NAME,
                "version_code" to deviceOwnerManager.currentVersionCode().toString(),
                "device_owner" to caps.deviceOwner.toString(),
                "accessibility" to caps.accessibility.toString(),
                "media_projection" to caps.mediaProjection.toString(),
                "native_rust_core" to caps.nativeRustCore.toString(),
                "rust_core_version" to RustBridge.coreVersion(),
                "battery_pct" to tel.batteryPct.toString(),
                "is_charging" to tel.isCharging.toString(),
                "temperature_c" to (tel.temperatureC?.toString() ?: "unknown"),
                "in_meeting" to tel.inMeeting.toString(),
                "uptime_sec" to tel.uptimeSec.toString(),
                "connection_degraded" to AgentRuntimeState.connection.value.isDegraded.toString(),
                "consecutive_reconnect_failures" to
                    AgentRuntimeState.connection.value.consecutiveFailures.toString(),
            ),
            completedAtMs = System.currentTimeMillis(),
        )
    }

    private fun handleCastingDiagnose(request: ActionRequest): ActionResult {
        val diagnostics = telemetryCollector.collectCastingDiagnostics()
        return ActionResult(
            actionId = request.actionId,
            command = request.command,
            status = ActionStatus.SUCCEEDED,
            code = "OK",
            message = "Casting diagnostics collected.",
            details = diagnostics,
            completedAtMs = System.currentTimeMillis(),
        )
    }

    private fun handleCacheClear(request: ActionRequest): ActionResult {
        var deletedCount = 0
        var freedBytes = 0L
        val cacheRoot = appContext.cacheDir
        if (cacheRoot != null && cacheRoot.exists()) {
            cacheRoot.walkBottomUp().forEach { entry ->
                if (entry != cacheRoot) {
                    val size = if (entry.isFile) entry.length() else 0L
                    if (entry.delete()) {
                        deletedCount += 1
                        freedBytes += size
                    }
                }
            }
        }
        return ActionResult(
            actionId = request.actionId,
            command = request.command,
            status = ActionStatus.SUCCEEDED,
            code = "OK",
            message = "Cleared panel agent cache ($deletedCount entries, $freedBytes bytes).",
            details = mapOf(
                "deleted_entries" to deletedCount.toString(),
                "freed_bytes" to freedBytes.toString(),
            ),
            completedAtMs = System.currentTimeMillis(),
        )
    }

    private fun handleAppRestart(request: ActionRequest): ActionResult {
        runCatching {
            val launchIntent = Intent(appContext, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            }
            appContext.startActivity(launchIntent)
        }
        onRestartRequested()
        return ActionResult(
            actionId = request.actionId,
            command = request.command,
            status = ActionStatus.SUCCEEDED,
            code = "RESTART_SCHEDULED",
            message = "Panel agent restart scheduled.",
            completedAtMs = System.currentTimeMillis(),
        )
    }

    private fun handleOtaAction(request: ActionRequest, install: Boolean): ActionResult {
        val manifestJson = request.args["manifest_json"].orEmpty()
        val artifactUrl = request.args["artifact_url"].orEmpty()
        if (manifestJson.isBlank()) {
            return ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.FAILED,
                code = "MISSING_MANIFEST_JSON",
                message = "Action requires 'manifest_json' argument.",
                completedAtMs = System.currentTimeMillis(),
            )
        }
        if (artifactUrl.isBlank()) {
            return ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.FAILED,
                code = "MISSING_ARTIFACT_URL",
                message = "Action requires 'artifact_url' argument.",
                completedAtMs = System.currentTimeMillis(),
            )
        }

        val config = configStore.load()
        val urlCheck = AgentUrlPolicy.validateOtaArtifactUrl(
            artifactUrl = artifactUrl,
            allowLocalDevCleartext = config.allowLocalDevWs,
        )
        if (urlCheck is UrlPolicyResult.Rejected) {
            return ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.DENIED,
                code = urlCheck.code,
                message = urlCheck.reason,
                completedAtMs = System.currentTimeMillis(),
            )
        }

        val trustedPublicKeyHex = config.trustedOtaPublicKeyHex
        val pinnedCertSha256 = config.pinnedApkCertSha256
            .ifBlank { deviceOwnerManager.currentInstalledCertSha256Hex().orEmpty() }
        val expectedChannel = request.args["channel"]?.ifBlank { null } ?: config.otaChannel

        val otaDir = File(appContext.cacheDir, "ota").apply { mkdirs() }
        val stagedApk = File(otaDir, "staged-${request.actionId.replace(SAFE_ID_REGEX, "_")}.apk")
        return try {
            val downloadResult = downloadBoundedApk((urlCheck as UrlPolicyResult.Allowed).normalizedUrl, stagedApk)
            if (downloadResult.isFailure) {
                return ActionResult(
                    actionId = request.actionId,
                    command = request.command,
                    status = ActionStatus.FAILED,
                    code = "OTA_DOWNLOAD_FAILED",
                    message = downloadResult.exceptionOrNull()?.message ?: "APK download failed.",
                    completedAtMs = System.currentTimeMillis(),
                )
            }

            if (!install) {
                val verification = deviceOwnerManager.verifyStagedApk(
                    apkFile = stagedApk,
                    manifestJson = manifestJson,
                    trustedPublicKeyHex = trustedPublicKeyHex,
                    expectedChannel = expectedChannel,
                    pinnedCertSha256Hex = pinnedCertSha256,
                )
                ActionResult(
                    actionId = request.actionId,
                    command = request.command,
                    status = if (verification.ok) ActionStatus.SUCCEEDED else ActionStatus.FAILED,
                    code = verification.code,
                    message = verification.message,
                    details = mapOf(
                        "verifier" to verification.verifier,
                        "version_code" to (verification.versionCode?.toString() ?: ""),
                        "version_name" to (verification.versionName ?: ""),
                        "sha256_hex" to (verification.sha256Hex ?: ""),
                    ),
                    completedAtMs = System.currentTimeMillis(),
                )
            } else {
                val outcome = deviceOwnerManager.installVerifiedApk(
                    actionId = request.actionId,
                    apkFile = stagedApk,
                    manifestJson = manifestJson,
                    trustedPublicKeyHex = trustedPublicKeyHex,
                    expectedChannel = expectedChannel,
                    pinnedCertSha256Hex = pinnedCertSha256,
                )
                ActionResult(
                    actionId = request.actionId,
                    command = request.command,
                    status = if (outcome.ok) ActionStatus.SUCCEEDED else ActionStatus.FAILED,
                    code = outcome.code,
                    message = outcome.message,
                    details = outcome.details,
                    completedAtMs = System.currentTimeMillis(),
                )
            }
        } finally {
            runCatching { if (stagedApk.exists()) stagedApk.delete() }
        }
    }

    private fun handleDeviceReboot(request: ActionRequest): ActionResult {
        val reason = request.args["reason"]?.ifBlank { null } ?: "workdeck_remote_action"
        val res = deviceOwnerManager.safeReboot(reason)
        return if (res.isSuccess) {
            ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.SUCCEEDED,
                code = "REBOOT_INITIATED",
                message = "Safe Device Owner reboot initiated.",
                completedAtMs = System.currentTimeMillis(),
            )
        } else {
            ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.FAILED,
                code = "REBOOT_FAILED",
                message = res.exceptionOrNull()?.message ?: "Reboot failed.",
                completedAtMs = System.currentTimeMillis(),
            )
        }
    }

    private fun handleCastStart(request: ActionRequest): ActionResult {
        val config = configStore.load()
        val code = CastReceiverActivity.generateSixDigitCode()
        val intent = Intent(appContext, CastReceiverActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            putExtra(CastReceiverActivity.EXTRA_CAST_CODE, code)
        }
        return runCatching {
            appContext.startActivity(intent)
            ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.SUCCEEDED,
                code = "CAST_RECEIVER_STARTED",
                message = "Wireless cast receiver ready with 6-digit code.",
                details = mapOf(
                    "cast_code" to code,
                    "room_name" to config.roomName,
                ),
                completedAtMs = System.currentTimeMillis(),
            )
        }.getOrElse { err ->
            Log.e(TAG, "Failed to start CastReceiverActivity", err)
            ActionResult(
                actionId = request.actionId,
                command = request.command,
                status = ActionStatus.FAILED,
                code = "CAST_START_FAILED",
                message = "Unable to launch cast receiver: ${err.message}",
                completedAtMs = System.currentTimeMillis(),
            )
        }
    }

    private fun handleCastStop(request: ActionRequest): ActionResult {
        val config = configStore.load()
        val prev = AgentRuntimeState.castReceiverState.value
        AgentRuntimeState.updateCastReceiverState(
            CastReceiverState(
                mode = CastReceiverMode.STOPPED,
                castCode = prev.castCode,
                roomName = config.roomName,
            ),
        )
        AgentRuntimeState.reportCastState(
            CastStateReport(
                mode = CastReceiverMode.STOPPED,
                castCode = prev.castCode,
                roomName = config.roomName,
                sessionId = prev.sessionId,
                presenterName = prev.presenterName,
            ),
        )
        return ActionResult(
            actionId = request.actionId,
            command = request.command,
            status = ActionStatus.SUCCEEDED,
            code = "CAST_STOPPED",
            message = "Wireless casting stopped.",
            completedAtMs = System.currentTimeMillis(),
        )
    }

    private fun downloadBoundedApk(url: String, destination: File): Result<File> = runCatching {
        val req = Request.Builder().url(url).get().build()
        httpClient.newCall(req).execute().use { response ->
            if (!response.isSuccessful) {
                throw IllegalStateException("HTTP ${response.code} downloading OTA artifact.")
            }
            val body = response.body ?: throw IllegalStateException("Empty OTA response body.")
            val contentLength = body.contentLength()
            if (contentLength > MAX_OTA_APK_BYTES) {
                throw IllegalStateException("OTA artifact exceeds ${MAX_OTA_APK_BYTES} byte limit.")
            }
            var totalBytes = 0L
            body.byteStream().use { input ->
                FileOutputStream(destination).use { output ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        val read = input.read(buffer)
                        if (read <= 0) break
                        totalBytes += read
                        if (totalBytes > MAX_OTA_APK_BYTES) {
                            throw IllegalStateException("OTA download exceeded ${MAX_OTA_APK_BYTES} byte limit.")
                        }
                        output.write(buffer, 0, read)
                    }
                }
            }
            if (totalBytes <= 0L) {
                throw IllegalStateException("Downloaded OTA artifact was empty.")
            }
        }
        destination
    }

    companion object {
        private const val TAG = "WorkdeckActionDispatch"
        private const val MAX_OTA_APK_BYTES = 256L * 1024L * 1024L
        private val SAFE_ID_REGEX = Regex("[^A-Za-z0-9._-]")
    }
}
