// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.workdeck.panelagent.BuildConfig
import org.workdeck.panelagent.R
import org.workdeck.panelagent.capture.CastPinVerificationResult
import org.workdeck.panelagent.capture.ScreenCaptureService
import org.workdeck.panelagent.input.PanelAccessibilityService
import org.workdeck.panelagent.mdm.DeviceOwnerManager
import org.workdeck.panelagent.protocol.ActionRequest
import org.workdeck.panelagent.protocol.AgentEnvelope
import org.workdeck.panelagent.protocol.AgentHeartbeat
import org.workdeck.panelagent.protocol.AgentHello
import org.workdeck.panelagent.protocol.CastReceiverMode
import org.workdeck.panelagent.protocol.CastSessionStart
import org.workdeck.panelagent.protocol.CastSessionStop
import org.workdeck.panelagent.protocol.CastStateReport
import org.workdeck.panelagent.protocol.ClipboardTextEvent
import org.workdeck.panelagent.protocol.ConsentDecision
import org.workdeck.panelagent.protocol.ConsentPrompt
import org.workdeck.panelagent.protocol.EncodedVideoFrame
import org.workdeck.panelagent.protocol.HelloAck
import org.workdeck.panelagent.protocol.KeepAliveEvent
import org.workdeck.panelagent.protocol.PingMessage
import org.workdeck.panelagent.protocol.PongMessage
import org.workdeck.panelagent.protocol.ServerEnvelope
import org.workdeck.panelagent.protocol.SessionCloseEvent
import org.workdeck.panelagent.protocol.SessionStatusReport
import org.workdeck.panelagent.protocol.SystemActionEvent
import org.workdeck.panelagent.protocol.TelepaneControl
import org.workdeck.panelagent.protocol.TelepaneFrameCodec
import org.workdeck.panelagent.protocol.TextSequenceEvent
import org.workdeck.panelagent.protocol.TouchEvent
import org.workdeck.panelagent.protocol.WireJson
import org.workdeck.panelagent.ui.MainActivity
import java.util.Locale
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Persistent OkHttp WebSocket foreground service connecting the Android conference panel to
 * `workdeck-server` at `/ws/agent/{panel_id}`.
 *
 * Security & operational guarantees:
 * - Zero tokens in URL query strings; authenticates via first-frame `AgentHello`.
 * - Strict `wss://` enforcement (cleartext `ws://` only for explicit local/loopback dev).
 * - Exponential backoff reconnect with jitter.
 * - Periodic telemetry heartbeat.
 * - Consent-first enforcement: remote input blocked prior to approval, touches cancelled on
 *   revoke/disconnect.
 * - Backpressure-bounded binary `TPVF` frame streaming.
 */
class AgentWebSocketService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val shouldReconnect = AtomicBoolean(false)

    private lateinit var configStore: AgentConfigStore
    private lateinit var deviceOwnerManager: DeviceOwnerManager
    private lateinit var telemetryCollector: TelemetryCollector
    private lateinit var actionDispatcher: ActionDispatcher
    private lateinit var httpClient: OkHttpClient

    @Volatile
    private var activeWebSocket: WebSocket? = null

    @Volatile
    private var activeEndpointIsTls: Boolean = false

    @Volatile
    private var heartbeatIntervalMs: Long = DEFAULT_HEARTBEAT_INTERVAL_MS

    private var reconnectJob: Job? = null
    private var heartbeatJob: Job? = null
    private val reconnectBackoff = ReconnectBackoffPolicy()

    override fun onCreate() {
        super.onCreate()
        configStore = AgentConfigStore(this)
        deviceOwnerManager = DeviceOwnerManager(this)
        telemetryCollector = TelemetryCollector(this, deviceOwnerManager)
        httpClient = OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.MILLISECONDS) // required for long-lived WebSockets
            .writeTimeout(15, TimeUnit.SECONDS)
            .pingInterval(20, TimeUnit.SECONDS)
            .build()

        actionDispatcher = ActionDispatcher(
            context = this,
            configStore = configStore,
            deviceOwnerManager = deviceOwnerManager,
            telemetryCollector = telemetryCollector,
            httpClient = httpClient,
            onRestartRequested = {
                serviceScope.launch {
                    delay(500L)
                    reconnectNow()
                }
            },
        )

        AgentRuntimeState.setOnConsentRevokedListener { sessionId, reason ->
            PanelAccessibilityService.instance?.cancelAllActiveTouches("consent_revoked:$reason")
            stopService(ScreenCaptureService.stopIntent(applicationContext))
            sendEnvelope(
                SessionStatusReport(
                    sessionId = sessionId,
                    state = "revoked",
                    detail = reason,
                ),
            )
        }

        AgentRuntimeState.setTransportHooks(
            frameSink = ::sendVideoFrame,
            castSink = { report -> sendEnvelope(report) },
            consentSink = { decision -> sendEnvelope(decision) },
        )
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_DISCONNECT -> {
                shouldReconnect.set(false)
                reconnectBackoff.recordConnected()
                disconnectInternal("Disconnected by operator")
                stopSelf()
                return START_NOT_STICKY
            }

            ACTION_CONNECT, null -> {
                promoteToForeground("Connecting to Workdeck control plane...")
                shouldReconnect.set(true)
                reconnectBackoff.recordConnected()
                connectNow()
                return START_STICKY
            }

            else -> return START_NOT_STICKY
        }
    }

    override fun onDestroy() {
        shouldReconnect.set(false)
        disconnectInternal("Service stopped")
        AgentRuntimeState.setTransportHooks(null, null, null)
        AgentRuntimeState.setOnConsentRevokedListener(null)
        serviceScope.cancel()
        httpClient.dispatcher.executorService.shutdown()
        httpClient.connectionPool.evictAll()
        super.onDestroy()
    }

    private fun reconnectNow() {
        disconnectInternal("Reconnecting")
        if (shouldReconnect.get()) {
            reconnectBackoff.recordConnected()
            connectNow()
        }
    }

    private fun connectNow() {
        reconnectJob?.cancel()
        heartbeatJob?.cancel()

        val config = configStore.load()
        val policyResult = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = config.serverUrl,
            panelId = config.panelId,
            allowLocalDevCleartext = config.allowLocalDevWs,
        )
        if (policyResult is UrlPolicyResult.Rejected) {
            Log.w(TAG, "URL policy rejected connection: ${policyResult.code} - ${policyResult.reason}")
            shouldReconnect.set(false)
            AgentRuntimeState.updateConnection(
                ConnectionStatusSnapshot(
                    state = ConnectionState.ERROR,
                    detail = "${policyResult.code}: ${policyResult.reason}",
                ),
            )
            updateForegroundNotification("Connection blocked: ${policyResult.code}")
            return
        }

        val allowed = policyResult as UrlPolicyResult.Allowed
        activeEndpointIsTls = allowed.isTls
        val failures = reconnectBackoff.consecutiveFailures
        val degraded = reconnectBackoff.isDegraded
        val watchdogPrefix = if (degraded) "[DEGRADED #$failures] " else ""
        AgentRuntimeState.updateConnection(
            ConnectionStatusSnapshot(
                state = ConnectionState.CONNECTING,
                detail = "${watchdogPrefix}Connecting to ${allowed.normalizedUrl}",
                activeUrl = allowed.normalizedUrl,
                consecutiveFailures = failures,
                isDegraded = degraded,
            ),
        )
        updateForegroundNotification("${watchdogPrefix}Connecting to ${allowed.normalizedUrl}")

        val request = Request.Builder()
            .url(allowed.normalizedUrl)
            .header("User-Agent", "WorkdeckPanelAgent/${BuildConfig.VERSION_NAME} (Android ${Build.VERSION.SDK_INT})")
            .build()

        activeWebSocket?.cancel()
        activeWebSocket = httpClient.newWebSocket(request, PanelWebSocketListener(config, allowed.normalizedUrl))
    }

    private fun disconnectInternal(reason: String) {
        reconnectJob?.cancel()
        heartbeatJob?.cancel()
        AgentRuntimeState.consentManager.onDisconnected(reason)
        PanelAccessibilityService.instance?.cancelAllActiveTouches(reason)
        runCatching { activeWebSocket?.close(1000, reason.take(100)) }
        activeWebSocket = null
        AgentRuntimeState.updateConnection(
            ConnectionStatusSnapshot(
                state = ConnectionState.DISCONNECTED,
                detail = reason,
            ),
        )
    }

    private fun scheduleReconnect(errorDetail: String) {
        if (!shouldReconnect.get()) return
        reconnectJob?.cancel()
        val delayMs = reconnectBackoff.recordFailure()
        val failures = reconnectBackoff.consecutiveFailures
        val degraded = reconnectBackoff.isDegraded
        val delaySeconds = String.format(Locale.US, "%.1f", delayMs / 1000.0)
        val watchdogPrefix = if (degraded) "[DEGRADED #$failures] " else ""
        reconnectJob = serviceScope.launch {
            AgentRuntimeState.updateConnection(
                ConnectionStatusSnapshot(
                    state = ConnectionState.CONNECTING,
                    detail = "${watchdogPrefix}$errorDetail — retrying in ${delaySeconds}s",
                    consecutiveFailures = failures,
                    isDegraded = degraded,
                ),
            )
            val notifText = if (degraded) {
                "Degraded ($failures failures) — retrying in ${delayMs / 1000L}s..."
            } else {
                "Reconnecting in ${delayMs / 1000L}s (attempt #$failures)..."
            }
            updateForegroundNotification(notifText)
            delay(delayMs)
            if (isActive && shouldReconnect.get()) {
                connectNow()
            }
        }
    }

    private fun startHeartbeatLoop(panelId: String) {
        heartbeatJob?.cancel()
        heartbeatJob = serviceScope.launch {
            while (isActive && activeWebSocket != null) {
                delay(heartbeatIntervalMs)
                val now = System.currentTimeMillis()
                val sent = sendEnvelope(
                    AgentHeartbeat(
                        panelId = panelId,
                        timestampMs = now,
                        capabilities = telemetryCollector.collectCapabilities(),
                        telemetry = telemetryCollector.collectTelemetry(),
                        activeSessionId = AgentRuntimeState.consentManager.activeSessionId(),
                    ),
                )
                if (sent) {
                    val current = AgentRuntimeState.connection.value
                    AgentRuntimeState.updateConnection(current.copy(lastHeartbeatMs = now))
                }
            }
        }
    }

    private fun sendEnvelope(envelope: AgentEnvelope): Boolean {
        val ws = activeWebSocket ?: return false
        return runCatching {
            val text = WireJson.encodeToString(AgentEnvelope.serializer(), envelope)
            ws.send(text)
        }.onFailure { err ->
            Log.w(TAG, "Failed to send AgentEnvelope: ${err.message}")
        }.getOrDefault(false)
    }

    fun sendVideoFrame(frame: EncodedVideoFrame): Boolean {
        val ws = activeWebSocket ?: return false
        if (ws.queueSize() > MAX_WS_QUEUE_BYTES) {
            return false // drop frame under network congestion
        }
        val packet = runCatching { TelepaneFrameCodec.encode(frame) }.getOrNull() ?: return false
        return ws.send(packet.toByteString(0, packet.size))
    }

    private inner class PanelWebSocketListener(
        private val config: AgentConfig,
        private val endpointUrl: String,
    ) : WebSocketListener() {

        override fun onOpen(webSocket: WebSocket, response: Response) {
            Log.i(TAG, "WebSocket opened: $endpointUrl; sending first-frame AgentHello.")
            val hello = AgentHello(
                panelId = config.panelId,
                endpointUri = config.endpointUri,
                roomName = config.roomName,
                model = Build.MODEL,
                manufacturer = Build.MANUFACTURER,
                androidApiLevel = Build.VERSION.SDK_INT,
                appVersion = BuildConfig.VERSION_NAME,
                versionCode = deviceOwnerManager.currentVersionCode(),
                authToken = config.authToken.ifBlank { null },
                capabilities = telemetryCollector.collectCapabilities(),
                telemetry = telemetryCollector.collectTelemetry(),
            )
            sendEnvelope(hello)
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            val message = runCatching {
                WireJson.decodeFromString(ServerEnvelope.serializer(), text)
            }.getOrElse { err ->
                Log.w(TAG, "Ignoring malformed server JSON message: ${err.message}")
                return
            }
            handleServerMessage(message)
        }

        override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
            val decoded = TelepaneFrameCodec.decode(bytes.toByteArray())
            val frame = decoded.getOrElse { err ->
                Log.w(TAG, "Dropped invalid binary TPVF frame: ${err.message}")
                return
            }
            val castState = AgentRuntimeState.castReceiverState.value
            if (castState.mode == CastReceiverMode.RECEIVER_READY || castState.mode == CastReceiverMode.RECEIVING) {
                AgentRuntimeState.emitIncomingCastFrame(frame)
            }
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            Log.i(TAG, "WebSocket closing code=$code reason=$reason")
            webSocket.close(1000, null)
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            Log.w(TAG, "WebSocket closed code=$code reason=$reason")
            if (activeWebSocket === webSocket) {
                activeWebSocket = null
            }
            heartbeatJob?.cancel()
            AgentRuntimeState.consentManager.onDisconnected("Connection closed ($code)")
            PanelAccessibilityService.instance?.cancelAllActiveTouches("ws_closed")
            if (shouldReconnect.get()) {
                scheduleReconnect("Closed ($code)")
            } else {
                AgentRuntimeState.updateConnection(
                    ConnectionStatusSnapshot(
                        state = ConnectionState.DISCONNECTED,
                        detail = "Disconnected ($code)",
                    ),
                )
            }
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            val errDetail = t.message ?: t.javaClass.simpleName
            Log.w(TAG, "WebSocket failure: $errDetail")
            if (activeWebSocket === webSocket) {
                activeWebSocket = null
            }
            heartbeatJob?.cancel()
            AgentRuntimeState.consentManager.onDisconnected("Connection failed: $errDetail")
            PanelAccessibilityService.instance?.cancelAllActiveTouches("ws_failure")
            if (shouldReconnect.get()) {
                scheduleReconnect("Connection failed: $errDetail")
            } else {
                AgentRuntimeState.updateConnection(
                    ConnectionStatusSnapshot(
                        state = ConnectionState.ERROR,
                        detail = errDetail,
                    ),
                )
            }
        }
    }

    private fun handleServerMessage(message: ServerEnvelope) {
        when (message) {
            is HelloAck -> {
                if (!message.accepted) {
                    val reason = message.reason ?: "Registration rejected by server"
                    Log.e(TAG, "AgentHello rejected: $reason")
                    shouldReconnect.set(false)
                    disconnectInternal(reason)
                    AgentRuntimeState.updateConnection(
                        ConnectionStatusSnapshot(
                            state = ConnectionState.ERROR,
                            detail = "Rejected: $reason",
                        ),
                    )
                    return
                }
                reconnectBackoff.recordConnected()
                heartbeatIntervalMs = message.heartbeatIntervalMs.coerceIn(5_000L, 60_000L)
                if (activeEndpointIsTls) {
                    configStore.bootstrapOtaPinsIfUnset(
                        trustedPublicKeyHex = message.trustedOtaPublicKeyHex,
                        pinnedCertSha256 = message.pinnedApkCertSha256,
                    )
                }
                AgentRuntimeState.updateConnection(
                    ConnectionStatusSnapshot(
                        state = ConnectionState.CONNECTED,
                        detail = "Registered as ${message.panelId}",
                        activeUrl = AgentRuntimeState.connection.value.activeUrl,
                        lastHeartbeatMs = System.currentTimeMillis(),
                        consecutiveFailures = 0,
                        isDegraded = false,
                    ),
                )
                updateForegroundNotification("Connected (${message.panelId})")
                startHeartbeatLoop(message.panelId)

                // Re-publish cast receiver readiness with a fresh non-expired PIN if receiver screen is open.
                val castState = AgentRuntimeState.castReceiverState.value
                if (castState.mode == CastReceiverMode.RECEIVER_READY && !castState.castCode.isNullOrBlank()) {
                    val activePin = AgentRuntimeState.castPinPolicy.currentPin()
                    if (activePin != castState.castCode) {
                        AgentRuntimeState.updateCastReceiverState(castState.copy(castCode = activePin))
                    }
                    sendEnvelope(
                        CastStateReport(
                            mode = CastReceiverMode.RECEIVER_READY,
                            castCode = activePin,
                            roomName = castState.roomName,
                        ),
                    )
                }
            }

            is ActionRequest -> {
                serviceScope.launch {
                    val result = actionDispatcher.dispatch(message)
                    sendEnvelope(result)
                }
            }

            is ConsentPrompt -> {
                Log.i(
                    TAG,
                    "Incoming consent prompt session=${message.sessionId} requester=${message.requesterId} mode=${message.mode}",
                )
                AgentRuntimeState.consentManager.onPromptReceived(message)
                postConsentPromptNotification(message)
            }

            is TelepaneControl -> handleTelepaneControl(message)

            is CastSessionStart -> {
                val current = AgentRuntimeState.castReceiverState.value
                if (current.mode != CastReceiverMode.RECEIVER_READY || current.castCode == null) {
                    Log.w(TAG, "Ignored cast_session_start while cast receiver is not ready (mode=${current.mode}).")
                    return
                }
                when (val verdict = AgentRuntimeState.castPinPolicy.verifyPin(message.castCode)) {
                    CastPinVerificationResult.Matched -> {
                        AgentRuntimeState.updateCastReceiverState(
                            current.copy(
                                mode = CastReceiverMode.RECEIVING,
                                sessionId = message.sessionId,
                                presenterName = message.presenterName,
                                codec = message.codec,
                            ),
                        )
                        sendEnvelope(
                            CastStateReport(
                                mode = CastReceiverMode.RECEIVING,
                                castCode = current.castCode,
                                roomName = current.roomName,
                                sessionId = message.sessionId,
                                presenterName = message.presenterName,
                            ),
                        )
                    }

                    CastPinVerificationResult.Expired -> {
                        val rotatedPin = AgentRuntimeState.castPinPolicy.currentPin()
                        Log.w(TAG, "Rejected cast_session_start with expired cast PIN; rotated to fresh PIN.")
                        AgentRuntimeState.updateCastReceiverState(
                            current.copy(
                                mode = CastReceiverMode.RECEIVER_READY,
                                castCode = rotatedPin,
                                sessionId = null,
                                presenterName = null,
                            ),
                        )
                        sendEnvelope(
                            CastStateReport(
                                mode = CastReceiverMode.RECEIVER_READY,
                                castCode = rotatedPin,
                                roomName = current.roomName,
                            ),
                        )
                    }

                    is CastPinVerificationResult.LockedOut -> {
                        Log.w(
                            TAG,
                            "Blocked cast_session_start during PIN brute-force lockout (retryAfterMs=${verdict.retryAfterMs}).",
                        )
                    }

                    is CastPinVerificationResult.Rejected -> {
                        Log.w(
                            TAG,
                            "Rejected cast_session_start with invalid cast PIN (failed=${verdict.failedAttempts}, remaining=${verdict.remainingAttempts}).",
                        )
                    }
                }
            }

            is CastSessionStop -> {
                val current = AgentRuntimeState.castReceiverState.value
                if ((current.mode == CastReceiverMode.RECEIVING || current.mode == CastReceiverMode.RECEIVER_READY) &&
                    (current.sessionId == null || current.sessionId == message.sessionId)
                ) {
                    val activePin = AgentRuntimeState.castPinPolicy.currentPin()
                    AgentRuntimeState.updateCastReceiverState(
                        current.copy(
                            mode = CastReceiverMode.RECEIVER_READY,
                            castCode = activePin,
                            sessionId = null,
                            presenterName = null,
                        ),
                    )
                    sendEnvelope(
                        CastStateReport(
                            mode = CastReceiverMode.RECEIVER_READY,
                            castCode = activePin,
                            roomName = current.roomName,
                        ),
                    )
                }
            }

            is PingMessage -> {
                sendEnvelope(
                    PongMessage(
                        nonce = message.nonce,
                        timestampMs = System.currentTimeMillis(),
                    ),
                )
            }
        }
    }

    private fun handleTelepaneControl(control: TelepaneControl) {
        when (val event = control.event) {
            is SessionCloseEvent -> {
                AgentRuntimeState.consentManager.closeSession(control.sessionId, event.reason)
                PanelAccessibilityService.instance?.cancelAllActiveTouches("remote_session_close")
                stopService(ScreenCaptureService.stopIntent(applicationContext))
                sendEnvelope(
                    SessionStatusReport(
                        sessionId = control.sessionId,
                        state = "closed",
                        detail = event.reason,
                    ),
                )
            }

            is KeepAliveEvent -> Unit

            is TouchEvent -> {
                val svc = PanelAccessibilityService.instance
                if (svc == null) {
                    sendEnvelope(
                        SessionStatusReport(
                            sessionId = control.sessionId,
                            state = "accessibility_disabled",
                            detail = "PanelAccessibilityService is not enabled.",
                        ),
                    )
                    return
                }
                if (!svc.dispatchTouchEvent(control.sessionId, event)) {
                    reportBlockedIfUnapproved(control.sessionId)
                }
            }

            is SystemActionEvent -> {
                val svc = PanelAccessibilityService.instance ?: return
                if (!svc.dispatchSystemAction(control.sessionId, event.action)) {
                    reportBlockedIfUnapproved(control.sessionId)
                }
            }

            is TextSequenceEvent -> {
                val svc = PanelAccessibilityService.instance ?: return
                if (!svc.dispatchTextSequence(control.sessionId, event.text)) {
                    reportBlockedIfUnapproved(control.sessionId)
                }
            }

            is ClipboardTextEvent -> {
                val svc = PanelAccessibilityService.instance ?: return
                if (!svc.dispatchClipboardText(control.sessionId, event.text)) {
                    reportBlockedIfUnapproved(control.sessionId)
                }
            }
        }
    }

    private fun reportBlockedIfUnapproved(sessionId: String) {
        if (!AgentRuntimeState.consentManager.isSessionApproved(sessionId)) {
            sendEnvelope(
                SessionStatusReport(
                    sessionId = sessionId,
                    state = "blocked_no_consent",
                    detail = "Remote input blocked until explicitly approved on conference panel.",
                ),
            )
        }
    }

    private fun promoteToForeground(statusText: String) {
        ensureNotificationChannels()
        val notification = buildAgentNotification(statusText)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID_AGENT,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
        } else {
            startForeground(NOTIFICATION_ID_AGENT, notification)
        }
    }

    private fun updateForegroundNotification(statusText: String) {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        nm.notify(NOTIFICATION_ID_AGENT, buildAgentNotification(statusText))
    }

    private fun buildAgentNotification(statusText: String): Notification {
        val openIntent = Intent(this, MainActivity::class.java)
        val pendingOpen = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL_ID_AGENT)
            .setSmallIcon(R.drawable.ic_status_notification)
            .setContentTitle(getString(R.string.app_name))
            .setContentText(statusText)
            .setOngoing(true)
            .setContentIntent(pendingOpen)
            .build()
    }

    private fun postConsentPromptNotification(prompt: ConsentPrompt) {
        ensureNotificationChannels()
        val openIntent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        }
        val pendingOpen = PendingIntent.getActivity(
            this,
            NOTIFICATION_ID_CONSENT,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = NotificationCompat.Builder(this, CHANNEL_ID_CONSENT)
            .setSmallIcon(R.drawable.ic_status_notification)
            .setContentTitle(getString(R.string.consent_dialog_title))
            .setContentText("${prompt.requesterName} requested ${prompt.mode.name.lowercase()}: ${prompt.reason}")
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .setContentIntent(pendingOpen)
            .build()
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        nm.notify(NOTIFICATION_ID_CONSENT, notification)
    }

    private fun ensureNotificationChannels() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        nm.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID_AGENT,
                getString(R.string.notif_channel_agent),
                NotificationManager.IMPORTANCE_LOW,
            ),
        )
        nm.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID_CONSENT,
                getString(R.string.notif_channel_consent),
                NotificationManager.IMPORTANCE_HIGH,
            ),
        )
    }

    companion object {
        private const val TAG = "WorkdeckWsService"
        private const val CHANNEL_ID_AGENT = "workdeck_agent_service"
        private const val CHANNEL_ID_CONSENT = "workdeck_consent_prompts"
        private const val NOTIFICATION_ID_AGENT = 2001
        private const val NOTIFICATION_ID_CONSENT = 2003

        const val ACTION_CONNECT = "org.workdeck.panelagent.ws.CONNECT"
        const val ACTION_DISCONNECT = "org.workdeck.panelagent.ws.DISCONNECT"

        private const val DEFAULT_HEARTBEAT_INTERVAL_MS = 15_000L
        private const val MAX_WS_QUEUE_BYTES = 2L * 1024L * 1024L // 2 MiB backpressure ceiling

        fun connectIntent(context: Context): Intent =
            Intent(context, AgentWebSocketService::class.java).apply {
                action = ACTION_CONNECT
            }

        fun disconnectIntent(context: Context): Intent =
            Intent(context, AgentWebSocketService::class.java).apply {
                action = ACTION_DISCONNECT
            }
    }
}
