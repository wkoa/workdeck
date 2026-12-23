// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.content.ContextCompat

/**
 * Automatically reconnects `AgentWebSocketService` after conference panel reboot when the
 * operator previously connected the panel (`autoConnect == true`).
 */
class BootCompletedReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED) return
        val config = AgentConfigStore(context).load()
        if (!config.autoConnect) return
        Log.i(TAG, "Boot completed; starting Workdeck AgentWebSocketService for ${config.panelId}.")
        ContextCompat.startForegroundService(context, AgentWebSocketService.connectIntent(context))
    }

    companion object {
        private const val TAG = "WorkdeckBootReceiver"
    }
}
