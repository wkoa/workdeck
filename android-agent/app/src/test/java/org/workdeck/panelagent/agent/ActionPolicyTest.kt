// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import org.junit.Assert.assertTrue
import org.junit.Test

class ActionPolicyTest {
    @Test
    fun allowsAllDocumentedPanelCommandsAndHardDeniesFactoryReset() {
        val expectedAllowed = listOf(
            "panel.health.inspect",
            "panel.casting.diagnose",
            "panel.cache.clear",
            "panel.app.restart",
            "panel.ota.verify",
            "panel.ota.install",
            "panel.device.reboot",
            "panel.cast.start",
            "panel.cast.stop",
        )
        for (cmd in expectedAllowed) {
            assertTrue("Expected $cmd to be allowed", ActionPolicy.evaluate(cmd) is ActionPolicyVerdict.Allowed)
        }

        assertTrue(ActionPolicy.evaluate("panel.factory.reset") is ActionPolicyVerdict.HardDenied)
        assertTrue(ActionPolicy.evaluate("panel.shell.exec") is ActionPolicyVerdict.NotAllowlisted)
        assertTrue(ActionPolicy.evaluate("") is ActionPolicyVerdict.NotAllowlisted)
    }
}
