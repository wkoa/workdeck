// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * Portable JSON provisioning bundle exported from Workdeck Web Console for rapid onboarding of
 * conference panels (copy/paste or USB/Bluetooth QR/barcode scanner).
 */
@Serializable
data class PanelProvisioningBundle(
    @SerialName("schema") val schema: String,
    @SerialName("server_url") val serverUrl: String,
    @SerialName("panel_id") val panelId: String,
    @SerialName("room_name") val roomName: String,
    @SerialName("auth_token") val authToken: String = "",
    @SerialName("ota_public_key_hex") val otaPublicKeyHex: String = "",
    @SerialName("pinned_cert_sha256") val pinnedCertSha256: String = "",
    @SerialName("allow_local_dev_ws") val allowLocalDevWs: Boolean = false,
)

/**
 * Validates and normalizes `workdeck-panel-provision-v1` JSON payloads before persisting any
 * connection settings or OTA trust anchors on the panel.
 */
object ProvisioningConfigParser {
    const val SCHEMA_V1: String = "workdeck-panel-provision-v1"

    private val HEX_64_REGEX = Regex("^[0-9a-fA-F]{64}$")

    private val ProvisionJson: Json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    fun parseAndValidate(rawJson: String): Result<PanelProvisioningBundle> =
        parseAndValidateWithHostClassifier(rawJson, AgentUrlPolicy::isLocalOrLoopbackHost)

    internal fun parseAndValidateWithHostClassifier(
        rawJson: String,
        hostClassifier: (String) -> Boolean,
    ): Result<PanelProvisioningBundle> {
        val trimmed = rawJson.trim()
        if (trimmed.isEmpty()) {
            return Result.failure(IllegalArgumentException("Provisioning JSON cannot be empty."))
        }

        val parsed = runCatching {
            ProvisionJson.decodeFromString(PanelProvisioningBundle.serializer(), trimmed)
        }.getOrElse { err ->
            return Result.failure(
                IllegalArgumentException("Malformed provisioning JSON: ${err.message}", err),
            )
        }

        val cleanSchema = parsed.schema.trim()
        if (cleanSchema != SCHEMA_V1) {
            return Result.failure(
                IllegalArgumentException(
                    "Unsupported provisioning schema '$cleanSchema'; expected '$SCHEMA_V1'.",
                ),
            )
        }

        val cleanServerUrl = parsed.serverUrl.trim()
        val cleanPanelId = parsed.panelId.trim()
        val cleanRoomName = parsed.roomName.trim()
        if (cleanRoomName.isEmpty()) {
            return Result.failure(IllegalArgumentException("Provisioning 'room_name' cannot be blank."))
        }

        val urlCheck = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = cleanServerUrl,
            panelId = cleanPanelId,
            allowLocalDevCleartext = parsed.allowLocalDevWs,
            hostClassifier = hostClassifier,
        )
        if (urlCheck is UrlPolicyResult.Rejected) {
            return Result.failure(
                IllegalArgumentException("${urlCheck.code}: ${urlCheck.reason}"),
            )
        }

        val cleanOtaKey = parsed.otaPublicKeyHex.trim().lowercase()
        if (cleanOtaKey.isNotEmpty() && !HEX_64_REGEX.matches(cleanOtaKey)) {
            return Result.failure(
                IllegalArgumentException(
                    "Invalid 'ota_public_key_hex': must be empty or exactly 64 hex characters.",
                ),
            )
        }

        val cleanPinnedCert = parsed.pinnedCertSha256.trim().lowercase()
        if (cleanPinnedCert.isNotEmpty() && !HEX_64_REGEX.matches(cleanPinnedCert)) {
            return Result.failure(
                IllegalArgumentException(
                    "Invalid 'pinned_cert_sha256': must be empty or exactly 64 hex characters.",
                ),
            )
        }

        return Result.success(
            parsed.copy(
                schema = cleanSchema,
                serverUrl = cleanServerUrl,
                panelId = cleanPanelId,
                roomName = cleanRoomName,
                otaPublicKeyHex = cleanOtaKey,
                pinnedCertSha256 = cleanPinnedCert,
            ),
        )
    }
}
