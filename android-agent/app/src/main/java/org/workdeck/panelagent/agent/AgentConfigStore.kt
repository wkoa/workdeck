// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import android.content.Context
import android.content.SharedPreferences
import java.security.SecureRandom

data class AgentConfig(
    val panelId: String,
    val roomName: String,
    val serverUrl: String,
    val authToken: String,
    val allowLocalDevWs: Boolean,
    val autoConnect: Boolean,
    val otaChannel: String,
    val trustedOtaPublicKeyHex: String,
    val pinnedApkCertSha256: String,
) {
    val endpointUri: String
        get() = "workgraph://endpoint/$panelId"
}

/**
 * Local panel configuration backed by private app SharedPreferences (`MODE_PRIVATE`).
 */
class AgentConfigStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun load(): AgentConfig {
        var panelId = prefs.getString(KEY_PANEL_ID, null)?.trim().orEmpty()
        if (panelId.isEmpty() || !AgentUrlPolicy.isValidPanelId(panelId)) {
            panelId = generateDefaultPanelId()
            prefs.edit().putString(KEY_PANEL_ID, panelId).apply()
        }
        return AgentConfig(
            panelId = panelId,
            roomName = prefs.getString(KEY_ROOM_NAME, DEFAULT_ROOM_NAME).orEmpty()
                .ifBlank { DEFAULT_ROOM_NAME },
            serverUrl = prefs.getString(KEY_SERVER_URL, DEFAULT_SERVER_URL).orEmpty()
                .ifBlank { DEFAULT_SERVER_URL },
            authToken = prefs.getString(KEY_AUTH_TOKEN, "").orEmpty(),
            allowLocalDevWs = prefs.getBoolean(KEY_ALLOW_DEV_WS, false),
            autoConnect = prefs.getBoolean(KEY_AUTO_CONNECT, false),
            otaChannel = prefs.getString(KEY_OTA_CHANNEL, DEFAULT_OTA_CHANNEL).orEmpty()
                .ifBlank { DEFAULT_OTA_CHANNEL },
            trustedOtaPublicKeyHex = prefs.getString(KEY_OTA_PUBLIC_KEY, "").orEmpty(),
            pinnedApkCertSha256 = prefs.getString(KEY_PINNED_CERT_SHA256, "").orEmpty(),
        )
    }

    fun saveConnectionSettings(
        panelId: String,
        roomName: String,
        serverUrl: String,
        authToken: String,
        allowLocalDevWs: Boolean,
        autoConnect: Boolean,
    ) {
        prefs.edit()
            .putString(KEY_PANEL_ID, panelId.trim())
            .putString(KEY_ROOM_NAME, roomName.trim())
            .putString(KEY_SERVER_URL, serverUrl.trim())
            .putString(KEY_AUTH_TOKEN, authToken)
            .putBoolean(KEY_ALLOW_DEV_WS, allowLocalDevWs)
            .putBoolean(KEY_AUTO_CONNECT, autoConnect)
            .apply()
    }

    fun getOtaPublicKeyHex(): String =
        prefs.getString(KEY_OTA_PUBLIC_KEY, "").orEmpty()

    fun setOtaPublicKeyHex(otaPublicKeyHex: String) {
        prefs.edit()
            .putString(KEY_OTA_PUBLIC_KEY, otaPublicKeyHex.trim().lowercase())
            .apply()
    }

    fun getPinnedCertSha256(): String =
        prefs.getString(KEY_PINNED_CERT_SHA256, "").orEmpty()

    fun setPinnedCertSha256(pinnedCertSha256: String) {
        prefs.edit()
            .putString(KEY_PINNED_CERT_SHA256, pinnedCertSha256.trim().lowercase())
            .apply()
    }

    /**
     * Persists a validated [PanelProvisioningBundle]. Non-empty OTA trust anchors in the bundle
     * update local pins; empty anchor fields preserve any existing local pins.
     */
    fun applyProvisioningBundle(bundle: PanelProvisioningBundle) {
        val editor = prefs.edit()
            .putString(KEY_PANEL_ID, bundle.panelId.trim())
            .putString(KEY_ROOM_NAME, bundle.roomName.trim())
            .putString(KEY_SERVER_URL, bundle.serverUrl.trim())
            .putString(KEY_AUTH_TOKEN, bundle.authToken)
            .putBoolean(KEY_ALLOW_DEV_WS, bundle.allowLocalDevWs)
        if (bundle.otaPublicKeyHex.isNotBlank()) {
            editor.putString(KEY_OTA_PUBLIC_KEY, bundle.otaPublicKeyHex.trim().lowercase())
        }
        if (bundle.pinnedCertSha256.isNotBlank()) {
            editor.putString(KEY_PINNED_CERT_SHA256, bundle.pinnedCertSha256.trim().lowercase())
        }
        editor.apply()
    }

    /**
     * Stores OTA trust anchors if not already explicitly pinned locally.
     * Existing locally provisioned trust pins always take precedence.
     */
    fun bootstrapOtaPinsIfUnset(trustedPublicKeyHex: String?, pinnedCertSha256: String?) {
        val editor = prefs.edit()
        var changed = false
        if (prefs.getString(KEY_OTA_PUBLIC_KEY, "").isNullOrBlank() && !trustedPublicKeyHex.isNullOrBlank()) {
            editor.putString(KEY_OTA_PUBLIC_KEY, trustedPublicKeyHex.trim())
            changed = true
        }
        if (prefs.getString(KEY_PINNED_CERT_SHA256, "").isNullOrBlank() && !pinnedCertSha256.isNullOrBlank()) {
            editor.putString(KEY_PINNED_CERT_SHA256, pinnedCertSha256.trim())
            changed = true
        }
        if (changed) editor.apply()
    }

    private fun generateDefaultPanelId(): String {
        val random = SecureRandom()
        val suffix = (0 until 6)
            .map { ALPHABET[random.nextInt(ALPHABET.length)] }
            .joinToString("")
        return "panel-$suffix"
    }

    companion object {
        private const val PREFS_NAME = "workdeck_panel_agent_config"
        private const val KEY_PANEL_ID = "panel_id"
        private const val KEY_ROOM_NAME = "room_name"
        private const val KEY_SERVER_URL = "server_url"
        private const val KEY_AUTH_TOKEN = "auth_token"
        private const val KEY_ALLOW_DEV_WS = "allow_dev_ws"
        private const val KEY_AUTO_CONNECT = "auto_connect"
        private const val KEY_OTA_CHANNEL = "ota_channel"
        private const val KEY_OTA_PUBLIC_KEY = "ota_public_key_hex"
        private const val KEY_PINNED_CERT_SHA256 = "pinned_apk_cert_sha256"

        private const val DEFAULT_ROOM_NAME = "Conference Room A"
        private const val DEFAULT_SERVER_URL = "wss://workdeck.example.com"
        private const val DEFAULT_OTA_CHANNEL = "stable"
        private const val ALPHABET = "abcdefghijklmnopqrstuvwxyz0123456789"
    }
}
