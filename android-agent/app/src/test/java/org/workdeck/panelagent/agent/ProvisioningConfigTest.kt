// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ProvisioningConfigTest {
    private val validOtaKey = "0123456789abcdef".repeat(4)
    private val validCertPin = "ABCDEF0123456789".repeat(4)

    @Test
    fun parsesValidProvisioningBundleAndNormalizesTrustAnchors() {
        val json = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com:8443",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "auth_token": "enroll-token-demo",
              "ota_public_key_hex": "$validOtaKey",
              "pinned_cert_sha256": "$validCertPin",
              "allow_local_dev_ws": false,
              "ignored_future_field": "ok"
            }
        """.trimIndent()

        val result = ProvisioningConfigParser.parseAndValidate(json)
        assertTrue("Expected valid provisioning bundle: ${result.exceptionOrNull()}", result.isSuccess)
        val bundle = result.getOrThrow()
        assertEquals(ProvisioningConfigParser.SCHEMA_V1, bundle.schema)
        assertEquals("wss://workdeck.example.com:8443", bundle.serverUrl)
        assertEquals("panel-conf-a", bundle.panelId)
        assertEquals("Conference Room A", bundle.roomName)
        assertEquals("enroll-token-demo", bundle.authToken)
        assertEquals(validOtaKey.lowercase(), bundle.otaPublicKeyHex)
        assertEquals(validCertPin.lowercase(), bundle.pinnedCertSha256)
        assertFalse(bundle.allowLocalDevWs)
    }

    @Test
    fun parsesMinimalBundleAndAllowsLoopbackWs() {
        val json = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "ws://127.0.0.1:8787",
              "panel_id": "panel-dev-1",
              "room_name": "Dev Bench"
            }
        """.trimIndent()

        val result = ProvisioningConfigParser.parseAndValidate(json)
        assertTrue("Loopback ws:// should be accepted: ${result.exceptionOrNull()}", result.isSuccess)
        val bundle = result.getOrThrow()
        assertEquals("", bundle.authToken)
        assertEquals("", bundle.otaPublicKeyHex)
        assertEquals("", bundle.pinnedCertSha256)
        assertFalse(bundle.allowLocalDevWs)
    }

    @Test
    fun rejectsWrongOrMissingSchema() {
        val wrongSchema = """
            {
              "schema": "workdeck-panel-provision-v2",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A"
            }
        """.trimIndent()
        val wrongResult = ProvisioningConfigParser.parseAndValidate(wrongSchema)
        assertTrue(wrongResult.isFailure)
        assertTrue(
            wrongResult.exceptionOrNull()?.message.orEmpty().contains("Unsupported provisioning schema"),
        )

        val missingSchema = """
            {
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A"
            }
        """.trimIndent()
        assertTrue(ProvisioningConfigParser.parseAndValidate(missingSchema).isFailure)
    }

    @Test
    fun rejectsNonLoopbackCleartextWsAndUnsafeUrls() {
        val nonLoopbackWs = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "ws://203.0.113.10:8787",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "allow_local_dev_ws": false
            }
        """.trimIndent()
        val rejected = ProvisioningConfigParser.parseAndValidateWithHostClassifier(
            rawJson = nonLoopbackWs,
            hostClassifier = { false },
        )
        assertTrue(rejected.isFailure)
        assertTrue(rejected.exceptionOrNull()?.message.orEmpty().contains("CLEARTEXT_WS_FORBIDDEN"))

        val publicWithDevFlag = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "ws://198.51.100.25:8787",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "allow_local_dev_ws": true
            }
        """.trimIndent()
        val rejectedPublic = ProvisioningConfigParser.parseAndValidateWithHostClassifier(
            rawJson = publicWithDevFlag,
            hostClassifier = { false },
        )
        assertTrue(rejectedPublic.isFailure)
        assertTrue(
            rejectedPublic.exceptionOrNull()?.message.orEmpty().contains("CLEARTEXT_WS_FORBIDDEN"),
        )

        val queryParamsUrl = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com?token=leak",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A"
            }
        """.trimIndent()
        assertTrue(ProvisioningConfigParser.parseAndValidate(queryParamsUrl).isFailure)

        val traversalPanelId = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "../escape",
              "room_name": "Conference Room A"
            }
        """.trimIndent()
        assertTrue(ProvisioningConfigParser.parseAndValidate(traversalPanelId).isFailure)
    }

    @Test
    fun rejectsInvalidOtaPublicKeyHexAndPinnedCertSha256() {
        val shortOtaKey = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "ota_public_key_hex": "deadbeef"
            }
        """.trimIndent()
        val shortKeyResult = ProvisioningConfigParser.parseAndValidate(shortOtaKey)
        assertTrue(shortKeyResult.isFailure)
        assertTrue(
            shortKeyResult.exceptionOrNull()?.message.orEmpty().contains("ota_public_key_hex"),
        )

        val nonHexOtaKey = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "ota_public_key_hex": "${"z".repeat(64)}"
            }
        """.trimIndent()
        assertTrue(ProvisioningConfigParser.parseAndValidate(nonHexOtaKey).isFailure)

        val badCertPin = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "pinned_cert_sha256": "${"a".repeat(63)}"
            }
        """.trimIndent()
        val badCertResult = ProvisioningConfigParser.parseAndValidate(badCertPin)
        assertTrue(badCertResult.isFailure)
        assertTrue(
            badCertResult.exceptionOrNull()?.message.orEmpty().contains("pinned_cert_sha256"),
        )

        val nonHexCertPin = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "Conference Room A",
              "pinned_cert_sha256": "${"g".repeat(64)}"
            }
        """.trimIndent()
        assertTrue(ProvisioningConfigParser.parseAndValidate(nonHexCertPin).isFailure)
    }

    @Test
    fun rejectsBlankAndMalformedJson() {
        assertTrue(ProvisioningConfigParser.parseAndValidate("").isFailure)
        assertTrue(ProvisioningConfigParser.parseAndValidate("   ").isFailure)
        assertTrue(ProvisioningConfigParser.parseAndValidate("{not valid json").isFailure)

        val blankRoom = """
            {
              "schema": "workdeck-panel-provision-v1",
              "server_url": "wss://workdeck.example.com",
              "panel_id": "panel-conf-a",
              "room_name": "   "
            }
        """.trimIndent()
        assertTrue(ProvisioningConfigParser.parseAndValidate(blankRoom).isFailure)
    }
}
