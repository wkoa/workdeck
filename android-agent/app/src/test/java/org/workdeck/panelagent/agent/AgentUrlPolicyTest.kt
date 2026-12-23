// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentUrlPolicyTest {
    @Test
    fun allowsWssAndAppendsCanonicalAgentPath() {
        val res = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = "wss://workdeck.example.com:8443",
            panelId = "panel-conf-a",
            allowLocalDevCleartext = false,
        )
        assertTrue(res is UrlPolicyResult.Allowed)
        assertEquals(
            "wss://workdeck.example.com:8443/ws/agent/panel-conf-a",
            (res as UrlPolicyResult.Allowed).normalizedUrl,
        )
    }

    @Test
    fun rejectsQueryParametersPreventingTokenLeakage() {
        val res = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = "wss://workdeck.example.com/ws/agent/panel-1?token=secret",
            panelId = "panel-1",
            allowLocalDevCleartext = false,
        )
        assertTrue(res is UrlPolicyResult.Rejected)
        assertEquals("QUERY_PARAMETERS_FORBIDDEN", (res as UrlPolicyResult.Rejected).code)
    }

    @Test
    fun rejectsPublicCleartextWsEvenWhenDevModeEnabled() {
        val res = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = "ws://192.0.2.10:8080",
            panelId = "panel-1",
            allowLocalDevCleartext = true,
            hostClassifier = { false },
        )
        assertTrue(res is UrlPolicyResult.Rejected)
        assertEquals("CLEARTEXT_WS_FORBIDDEN", (res as UrlPolicyResult.Rejected).code)
    }

    @Test
    fun allowsLoopbackWsAndLocalSiteNetWhenExplicitlyEnabled() {
        val loopback = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = "ws://127.0.0.1:8080",
            panelId = "panel-1",
            allowLocalDevCleartext = false,
        )
        assertTrue(loopback is UrlPolicyResult.Allowed)

        val localLab = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = "ws://lab-panel-hub.example.com:8080",
            panelId = "panel-1",
            allowLocalDevCleartext = true,
            hostClassifier = { true },
        )
        assertTrue(localLab is UrlPolicyResult.Allowed)
    }

    @Test
    fun rejectsPathTraversalPanelIds() {
        val res = AgentUrlPolicy.buildAndValidateAgentWsUrl(
            serverBaseUrl = "wss://workdeck.example.com",
            panelId = "../admin",
            allowLocalDevCleartext = false,
        )
        assertTrue(res is UrlPolicyResult.Rejected)
        assertEquals("INVALID_PANEL_ID", (res as UrlPolicyResult.Rejected).code)
    }
}
