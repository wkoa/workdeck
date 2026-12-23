// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.protocol

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WireProtocolTest {
    @Test
    fun agentHelloSerializesWithTypeTagAndSnakeCaseFields() {
        val hello: AgentEnvelope = AgentHello(
            panelId = "panel-conf-a",
            endpointUri = "workgraph://endpoint/panel-conf-a",
            roomName = "Conference Room A",
            model = "ConferencePanel-1",
            manufacturer = "Workdeck",
            androidApiLevel = 34,
            appVersion = "0.1.0",
            versionCode = 1L,
            authToken = "ephemeral-test-token",
            capabilities = AgentCapabilities(
                deviceOwner = true,
                accessibility = true,
                mediaProjection = false,
                castReceiver = true,
                nativeRustCore = false,
            ),
            telemetry = PanelTelemetry(
                batteryPct = 95,
                isCharging = true,
                temperatureC = 32.5,
                inMeeting = false,
                displayWidth = 1920,
                displayHeight = 1080,
                uptimeSec = 600L,
            ),
        )

        val json = WireJson.encodeToString(AgentEnvelope.serializer(), hello)
        assertTrue(json.contains("\"type\":\"agent_hello\""))
        assertTrue(json.contains("\"panel_id\":\"panel-conf-a\""))
        assertTrue(json.contains("\"endpoint_uri\":\"workgraph://endpoint/panel-conf-a\""))
        assertTrue(json.contains("\"device_owner\":true"))
        assertTrue(json.contains("\"auth_token\":\"ephemeral-test-token\""))

        val roundTrip = WireJson.decodeFromString(AgentEnvelope.serializer(), json)
        assertEquals(hello, roundTrip)
    }

    @Test
    fun serverEnvelopesDeserializeActionConsentAndTelepaneControl() {
        val actionJson = """
            {
              "type": "action_request",
              "action_id": "act-1",
              "command": "panel.health.inspect",
              "actor": "alice@example.com",
              "args": {}
            }
        """.trimIndent()
        val action = WireJson.decodeFromString(ServerEnvelope.serializer(), actionJson) as ActionRequest
        assertEquals("act-1", action.actionId)
        assertEquals("panel.health.inspect", action.command)

        val consentJson = """
            {
              "type": "consent_prompt",
              "session_id": "sess-99",
              "request_id": "req-99",
              "mode": "remote_control",
              "requester_name": "Alice",
              "requester_id": "alice@example.com",
              "reason": "Inspect HDMI routing",
              "capabilities_requested": ["screen_view", "touch_input", "system_actions"],
              "timeout_sec": 45
            }
        """.trimIndent()
        val prompt = WireJson.decodeFromString(ServerEnvelope.serializer(), consentJson) as ConsentPrompt
        assertEquals(SessionMode.REMOTE_CONTROL, prompt.mode)
        assertEquals("sess-99", prompt.sessionId)

        val touchJson = """
            {
              "type": "telepane_control",
              "session_id": "sess-99",
              "event": {
                "kind": "touch_event",
                "action": "down",
                "pointer_id": 0,
                "x_norm": 0.5,
                "y_norm": 0.25
              }
            }
        """.trimIndent()
        val ctrl = WireJson.decodeFromString(ServerEnvelope.serializer(), touchJson) as TelepaneControl
        val touch = ctrl.event as TouchEvent
        assertEquals(TouchAction.DOWN, touch.action)
        assertEquals(0.5f, touch.xNorm, 0.0001f)
        assertEquals(0.25f, touch.yNorm, 0.0001f)

        val sysJson = """
            {
              "type": "telepane_control",
              "session_id": "sess-99",
              "event": {
                "kind": "system_action",
                "action": "switch_input_source"
              }
            }
        """.trimIndent()
        val sysCtrl = WireJson.decodeFromString(ServerEnvelope.serializer(), sysJson) as TelepaneControl
        assertEquals(SystemAction.SWITCH_INPUT_SOURCE, (sysCtrl.event as SystemActionEvent).action)
    }
}
