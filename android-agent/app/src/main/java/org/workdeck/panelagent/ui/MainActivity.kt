// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.ui

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.InputType
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.launch
import org.workdeck.panelagent.R
import org.workdeck.panelagent.agent.ActiveConsentGrant
import org.workdeck.panelagent.agent.AgentConfigStore
import org.workdeck.panelagent.agent.AgentRuntimeState
import org.workdeck.panelagent.agent.AgentUrlPolicy
import org.workdeck.panelagent.agent.AgentWebSocketService
import org.workdeck.panelagent.agent.ConnectionState
import org.workdeck.panelagent.agent.ProvisioningConfigParser
import org.workdeck.panelagent.agent.UrlPolicyResult
import org.workdeck.panelagent.bridge.RustBridge
import org.workdeck.panelagent.capture.CastReceiverActivity
import org.workdeck.panelagent.capture.ScreenCaptureService
import org.workdeck.panelagent.mdm.DeviceOwnerManager
import org.workdeck.panelagent.protocol.ConsentPrompt

/**
 * Conference panel operator setup screen & live consent approval host.
 */
class MainActivity : AppCompatActivity() {
    private lateinit var configStore: AgentConfigStore
    private lateinit var deviceOwnerManager: DeviceOwnerManager

    private lateinit var textEndpointUri: TextView
    private lateinit var bannerActiveSession: LinearLayout
    private lateinit var textActiveSessionSummary: TextView
    private lateinit var buttonRevokeSession: Button
    private lateinit var badgeConnectionStatus: TextView
    private lateinit var inputPanelId: EditText
    private lateinit var inputRoomName: EditText
    private lateinit var inputServerUrl: EditText
    private lateinit var inputAuthToken: EditText
    private lateinit var checkboxAllowDevWs: CheckBox
    private lateinit var textConnectionDetail: TextView
    private lateinit var buttonConnect: Button
    private lateinit var buttonDisconnect: Button
    private lateinit var buttonImportProvisioning: Button

    private lateinit var badgeDeviceOwner: TextView
    private lateinit var badgeAccessibility: TextView
    private lateinit var badgeMediaProjection: TextView
    private lateinit var badgeCastReceiver: TextView
    private lateinit var badgeRustCore: TextView

    private lateinit var buttonOpenAccessibility: Button
    private lateinit var buttonToggleProjection: Button
    private lateinit var buttonOpenCastReceiver: Button
    private lateinit var textProvisioningCommand: TextView
    private lateinit var buttonCopyProvisioning: Button

    private var activeConsentDialog: AlertDialog? = null
    private var importProvisioningDialog: AlertDialog? = null
    private var displayedPromptRequestId: String? = null

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { _ ->
        // Foreground service still runs; granting notifications ensures visible status banner on API 33+.
    }

    private val mediaProjectionLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) { result ->
        val data = result.data
        if (result.resultCode == Activity.RESULT_OK && data != null) {
            ContextCompat.startForegroundService(
                this,
                ScreenCaptureService.startIntent(this, result.resultCode, data, codec = "jpeg"),
            )
        } else {
            Toast.makeText(this, "Screen sharing permission cancelled.", Toast.LENGTH_SHORT).show()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        configStore = AgentConfigStore(this)
        deviceOwnerManager = DeviceOwnerManager(this)

        bindViews()
        populateInitialConfig()
        wireButtons()
        requestNotificationPermissionIfNeeded()
        observeRuntimeState()
    }

    override fun onResume() {
        super.onResume()
        refreshCapabilityBadges()
    }

    override fun onDestroy() {
        activeConsentDialog?.dismiss()
        activeConsentDialog = null
        importProvisioningDialog?.dismiss()
        importProvisioningDialog = null
        displayedPromptRequestId = null
        super.onDestroy()
    }

    private fun bindViews() {
        textEndpointUri = findViewById(R.id.textEndpointUri)
        bannerActiveSession = findViewById(R.id.bannerActiveSession)
        textActiveSessionSummary = findViewById(R.id.textActiveSessionSummary)
        buttonRevokeSession = findViewById(R.id.buttonRevokeSession)
        badgeConnectionStatus = findViewById(R.id.badgeConnectionStatus)
        inputPanelId = findViewById(R.id.inputPanelId)
        inputRoomName = findViewById(R.id.inputRoomName)
        inputServerUrl = findViewById(R.id.inputServerUrl)
        inputAuthToken = findViewById(R.id.inputAuthToken)
        checkboxAllowDevWs = findViewById(R.id.checkboxAllowDevWs)
        textConnectionDetail = findViewById(R.id.textConnectionDetail)
        buttonConnect = findViewById(R.id.buttonConnect)
        buttonDisconnect = findViewById(R.id.buttonDisconnect)
        buttonImportProvisioning = findViewById(R.id.buttonImportProvisioning)

        badgeDeviceOwner = findViewById(R.id.badgeDeviceOwner)
        badgeAccessibility = findViewById(R.id.badgeAccessibility)
        badgeMediaProjection = findViewById(R.id.badgeMediaProjection)
        badgeCastReceiver = findViewById(R.id.badgeCastReceiver)
        badgeRustCore = findViewById(R.id.badgeRustCore)

        buttonOpenAccessibility = findViewById(R.id.buttonOpenAccessibility)
        buttonToggleProjection = findViewById(R.id.buttonToggleProjection)
        buttonOpenCastReceiver = findViewById(R.id.buttonOpenCastReceiver)
        textProvisioningCommand = findViewById(R.id.textProvisioningCommand)
        buttonCopyProvisioning = findViewById(R.id.buttonCopyProvisioning)
    }

    private fun populateInitialConfig() {
        val cfg = configStore.load()
        inputPanelId.setText(cfg.panelId)
        inputRoomName.setText(cfg.roomName)
        inputServerUrl.setText(cfg.serverUrl)
        inputAuthToken.setText(cfg.authToken)
        checkboxAllowDevWs.isChecked = cfg.allowLocalDevWs
        textEndpointUri.text = cfg.endpointUri
    }

    private fun wireButtons() {
        buttonConnect.setOnClickListener {
            val panelId = inputPanelId.text.toString().trim()
            val roomName = inputRoomName.text.toString().trim().ifBlank { "Conference Room A" }
            val serverUrl = inputServerUrl.text.toString().trim()
            val authToken = inputAuthToken.text.toString()
            val allowDevWs = checkboxAllowDevWs.isChecked

            when (
                val check = AgentUrlPolicy.buildAndValidateAgentWsUrl(
                    serverBaseUrl = serverUrl,
                    panelId = panelId,
                    allowLocalDevCleartext = allowDevWs,
                )
            ) {
                is UrlPolicyResult.Rejected -> {
                    textConnectionDetail.text = "${check.code}: ${check.reason}"
                    Toast.makeText(this, check.reason, Toast.LENGTH_LONG).show()
                    return@setOnClickListener
                }

                is UrlPolicyResult.Allowed -> {
                    configStore.saveConnectionSettings(
                        panelId = panelId,
                        roomName = roomName,
                        serverUrl = serverUrl,
                        authToken = authToken,
                        allowLocalDevWs = allowDevWs,
                        autoConnect = true,
                    )
                    textEndpointUri.text = "workgraph://endpoint/$panelId"
                    ContextCompat.startForegroundService(
                        this,
                        AgentWebSocketService.connectIntent(this),
                    )
                }
            }
        }

        buttonDisconnect.setOnClickListener {
            val cfg = configStore.load()
            configStore.saveConnectionSettings(
                panelId = cfg.panelId,
                roomName = cfg.roomName,
                serverUrl = cfg.serverUrl,
                authToken = cfg.authToken,
                allowLocalDevWs = cfg.allowLocalDevWs,
                autoConnect = false,
            )
            startService(AgentWebSocketService.disconnectIntent(this))
        }

        buttonImportProvisioning.setOnClickListener {
            showImportProvisioningDialog()
        }

        buttonOpenAccessibility.setOnClickListener {
            val intent = Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
            startActivity(intent)
        }

        buttonToggleProjection.setOnClickListener {
            if (AgentRuntimeState.screenCaptureActive.value) {
                stopService(ScreenCaptureService.stopIntent(this))
            } else {
                val mpm = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as? MediaProjectionManager
                if (mpm != null) {
                    mediaProjectionLauncher.launch(mpm.createScreenCaptureIntent())
                }
            }
        }

        buttonOpenCastReceiver.setOnClickListener {
            startActivity(Intent(this, CastReceiverActivity::class.java))
        }

        buttonRevokeSession.setOnClickListener {
            val decision = AgentRuntimeState.consentManager.revokeActive("Revoked by on-site user")
            if (decision != null) {
                AgentRuntimeState.sendConsentDecision(decision)
                Toast.makeText(this, "Remote session revoked immediately.", Toast.LENGTH_SHORT).show()
            }
        }

        buttonCopyProvisioning.setOnClickListener {
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            cm?.setPrimaryClip(
                ClipData.newPlainText("workdeck-dpm-cmd", textProvisioningCommand.text),
            )
            Toast.makeText(this, "Provisioning command copied.", Toast.LENGTH_SHORT).show()
        }
    }

    private fun showImportProvisioningDialog() {
        importProvisioningDialog?.dismiss()

        val density = resources.displayMetrics.density
        val padH = (20 * density).toInt()
        val padV = (8 * density).toInt()

        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(padH, padV, padH, padV)
        }

        val jsonInput = EditText(this).apply {
            hint = getString(R.string.hint_provisioning_json)
            inputType = InputType.TYPE_CLASS_TEXT or
                InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            isSingleLine = false
            setHorizontallyScrolling(false)
            minLines = 6
            maxLines = 12
            gravity = Gravity.TOP or Gravity.START
            typeface = Typeface.MONOSPACE
            textSize = 12f
        }

        val errorText = TextView(this).apply {
            visibility = View.GONE
            textSize = 12f
            setTextColor(ContextCompat.getColor(this@MainActivity, R.color.accent_danger))
            setPadding(0, padV, 0, 0)
        }

        container.addView(
            jsonInput,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ),
        )
        container.addView(
            errorText,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ),
        )

        val dialog = AlertDialog.Builder(this)
            .setTitle(R.string.dialog_import_provisioning_title)
            .setMessage(R.string.dialog_import_provisioning_message)
            .setView(container)
            .setNegativeButton(R.string.btn_cancel, null)
            .setPositiveButton(R.string.btn_import_apply, null)
            .create()

        dialog.setOnShowListener {
            jsonInput.requestFocus()
            dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.setOnClickListener {
                val rawJson = jsonInput.text?.toString().orEmpty()
                ProvisioningConfigParser.parseAndValidate(rawJson)
                    .onSuccess { bundle ->
                        configStore.applyProvisioningBundle(bundle)
                        populateInitialConfig()
                        val summary = buildString {
                            append(
                                getString(
                                    R.string.provisioning_import_success,
                                    bundle.panelId,
                                    bundle.roomName,
                                ),
                            )
                            val anchors = mutableListOf<String>()
                            if (bundle.otaPublicKeyHex.isNotEmpty()) anchors.add("OTA key pinned")
                            if (bundle.pinnedCertSha256.isNotEmpty()) anchors.add("APK cert pinned")
                            if (anchors.isNotEmpty()) {
                                append(" [")
                                append(anchors.joinToString(", "))
                                append("]")
                            }
                        }
                        textConnectionDetail.text = summary
                        Toast.makeText(this, summary, Toast.LENGTH_LONG).show()
                        dialog.dismiss()
                    }
                    .onFailure { err ->
                        val reason = err.message ?: "Invalid provisioning JSON"
                        val msg = getString(R.string.provisioning_import_failed, reason)
                        errorText.text = msg
                        errorText.visibility = View.VISIBLE
                        textConnectionDetail.text = msg
                    }
            }
        }
        dialog.setOnDismissListener {
            if (importProvisioningDialog === dialog) {
                importProvisioningDialog = null
            }
        }

        importProvisioningDialog = dialog
        dialog.show()
    }

    private fun observeRuntimeState() {
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch {
                    AgentRuntimeState.connection.collect { status ->
                        val showDegraded = status.isDegraded && status.state == ConnectionState.CONNECTING
                        badgeConnectionStatus.text = if (showDegraded) "DEGRADED" else status.state.name
                        val colorRes = when {
                            showDegraded -> R.color.accent_danger
                            status.state == ConnectionState.CONNECTED -> R.color.accent_success
                            status.state == ConnectionState.CONNECTING -> R.color.accent_warning
                            status.state == ConnectionState.ERROR -> R.color.accent_danger
                            else -> R.color.text_secondary
                        }
                        badgeConnectionStatus.setTextColor(ContextCompat.getColor(this@MainActivity, colorRes))
                        textConnectionDetail.text = status.detail
                    }
                }
                launch {
                    AgentRuntimeState.screenCaptureActive.collect { active ->
                        buttonToggleProjection.text = getString(
                            if (active) R.string.btn_stop_projection else R.string.btn_start_projection,
                        )
                        refreshCapabilityBadges()
                    }
                }
                launch {
                    AgentRuntimeState.accessibilityConnected.collect {
                        refreshCapabilityBadges()
                    }
                }
                launch {
                    AgentRuntimeState.castReceiverState.collect {
                        refreshCapabilityBadges()
                    }
                }
                launch {
                    AgentRuntimeState.consentManager.state.collect { consentUi ->
                        renderActiveGrantBanner(consentUi.activeGrant)
                        renderPendingConsentDialog(consentUi.pendingPrompt)
                    }
                }
            }
        }
    }

    private fun refreshCapabilityBadges() {
        val isDeviceOwner = deviceOwnerManager.isDeviceOwner()
        val isAccessibility = AgentRuntimeState.accessibilityConnected.value
        val isCapturing = AgentRuntimeState.screenCaptureActive.value
        val castState = AgentRuntimeState.castReceiverState.value
        val nativeLoaded = RustBridge.isNativeLoaded

        badgeDeviceOwner.text = if (isDeviceOwner) {
            "Device Owner MDM: ACTIVE (Silent Verified OTA & Safe Reboot enabled)"
        } else {
            "Device Owner MDM: Not Provisioned (run dpm set-device-owner on dedicated panel)"
        }

        badgeAccessibility.text = if (isAccessibility) {
            "Accessibility Remote Input: ENABLED (Consent-gated)"
        } else {
            "Accessibility Remote Input: Disabled (tap Open Accessibility Settings to enable)"
        }

        badgeMediaProjection.text = if (isCapturing) {
            "Screen Sharing (MediaProjection): STREAMING"
        } else {
            "Screen Sharing (MediaProjection): Idle"
        }

        val castDetail = castState.castCode?.let { "code=$it" } ?: "ready"
        badgeCastReceiver.text = "Wireless Cast Receiver: ${castState.mode.name} ($castDetail)"

        badgeRustCore.text = if (nativeLoaded) {
            "Rust Core (workdeck-android-core): NATIVE LOADED (${RustBridge.coreVersion()})"
        } else {
            "Rust Core (workdeck-android-core): Kotlin JCA Fallback (${RustBridge.coreVersion()})"
        }
    }

    private fun renderActiveGrantBanner(grant: ActiveConsentGrant?) {
        if (grant == null) {
            bannerActiveSession.visibility = View.GONE
            return
        }
        bannerActiveSession.visibility = View.VISIBLE
        textActiveSessionSummary.text =
            "ACTIVE REMOTE SESSION (${grant.mode.name}): ${grant.requesterName} (${grant.requesterId}) — capabilities: ${grant.capabilities.joinToString(", ")}"
    }

    private fun renderPendingConsentDialog(prompt: ConsentPrompt?) {
        if (prompt == null) {
            activeConsentDialog?.dismiss()
            activeConsentDialog = null
            displayedPromptRequestId = null
            return
        }
        if (displayedPromptRequestId == prompt.requestId && activeConsentDialog?.isShowing == true) {
            return
        }

        activeConsentDialog?.dismiss()
        val dialogView = LayoutInflater.from(this).inflate(R.layout.dialog_consent_prompt, null)
        dialogView.findViewById<TextView>(R.id.textConsentRequester).text =
            "${prompt.requesterName} (${prompt.requesterId})"
        dialogView.findViewById<TextView>(R.id.textConsentMode).text =
            "Requested Mode: ${prompt.mode.name} | Session: ${prompt.sessionId}"
        dialogView.findViewById<TextView>(R.id.textConsentReason).text =
            "Reason: ${prompt.reason}"
        val capsText = if (prompt.capabilitiesRequested.isEmpty()) {
            "Default capabilities for ${prompt.mode.name}"
        } else {
            "Capabilities: ${prompt.capabilitiesRequested.joinToString(", ")}"
        }
        dialogView.findViewById<TextView>(R.id.textConsentCapabilities).text = capsText

        val dialog = AlertDialog.Builder(this)
            .setTitle(R.string.consent_dialog_title)
            .setView(dialogView)
            .setCancelable(false)
            // Safe negative action prominently available alongside explicit approval.
            .setNegativeButton(R.string.btn_consent_reject) { _, _ ->
                val decision = AgentRuntimeState.consentManager.rejectPending(prompt.requestId)
                if (decision != null) {
                    AgentRuntimeState.sendConsentDecision(decision)
                }
                displayedPromptRequestId = null
            }
            .setPositiveButton(R.string.btn_consent_approve) { _, _ ->
                val decision = AgentRuntimeState.consentManager.approvePending(prompt.requestId)
                if (decision != null) {
                    AgentRuntimeState.sendConsentDecision(decision)
                }
                displayedPromptRequestId = null
            }
            .create()

        displayedPromptRequestId = prompt.requestId
        activeConsentDialog = dialog
        dialog.show()
        // Focus safe Reject button by default so accidental Enter/DPAD never grants remote control.
        dialog.getButton(AlertDialog.BUTTON_NEGATIVE)?.requestFocus()
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) {
                notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }
}
