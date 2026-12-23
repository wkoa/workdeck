// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

sealed interface ActionPolicyVerdict {
    data class Allowed(val command: String) : ActionPolicyVerdict
    data class HardDenied(val command: String, val reason: String) : ActionPolicyVerdict
    data class NotAllowlisted(val command: String) : ActionPolicyVerdict
}

/**
 * Authoritative local action allowlist and permanent safety hard-denies for conference panels.
 */
object ActionPolicy {
    const val CMD_HEALTH_INSPECT = "panel.health.inspect"
    const val CMD_CASTING_DIAGNOSE = "panel.casting.diagnose"
    const val CMD_CACHE_CLEAR = "panel.cache.clear"
    const val CMD_APP_RESTART = "panel.app.restart"
    const val CMD_OTA_VERIFY = "panel.ota.verify"
    const val CMD_OTA_INSTALL = "panel.ota.install"
    const val CMD_DEVICE_REBOOT = "panel.device.reboot"
    const val CMD_CAST_START = "panel.cast.start"
    const val CMD_CAST_STOP = "panel.cast.stop"

    const val CMD_FACTORY_RESET = "panel.factory.reset"

    val ALLOWLISTED_COMMANDS: Set<String> = setOf(
        CMD_HEALTH_INSPECT,
        CMD_CASTING_DIAGNOSE,
        CMD_CACHE_CLEAR,
        CMD_APP_RESTART,
        CMD_OTA_VERIFY,
        CMD_OTA_INSTALL,
        CMD_DEVICE_REBOOT,
        CMD_CAST_START,
        CMD_CAST_STOP,
    )

    val HARD_DENIED_COMMANDS: Set<String> = setOf(
        CMD_FACTORY_RESET,
    )

    fun evaluate(rawCommand: String): ActionPolicyVerdict {
        val cmd = rawCommand.trim()
        if (cmd in HARD_DENIED_COMMANDS) {
            return ActionPolicyVerdict.HardDenied(
                command = cmd,
                reason = "Command '$cmd' is permanently prohibited by Workdeck panel safety policy.",
            )
        }
        if (cmd in ALLOWLISTED_COMMANDS) {
            return ActionPolicyVerdict.Allowed(cmd)
        }
        return ActionPolicyVerdict.NotAllowlisted(cmd)
    }
}
