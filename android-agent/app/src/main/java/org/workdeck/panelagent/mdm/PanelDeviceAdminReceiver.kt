// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.mdm

import android.app.admin.DeviceAdminReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * Standard Android DeviceAdminReceiver for dedicated Workdeck conference panels.
 *
 * Provisioning command (on a fresh/unprovisioned conference panel):
 * `adb shell dpm set-device-owner org.workdeck.panelagent/.mdm.PanelDeviceAdminReceiver`
 */
class PanelDeviceAdminReceiver : DeviceAdminReceiver() {
    override fun onEnabled(context: Context, intent: Intent) {
        super.onEnabled(context, intent)
        Log.i(TAG, "Workdeck Panel Device Admin enabled.")
    }

    override fun onDisabled(context: Context, intent: Intent) {
        super.onDisabled(context, intent)
        Log.w(TAG, "Workdeck Panel Device Admin disabled.")
    }

    override fun onProfileProvisioningComplete(context: Context, intent: Intent) {
        super.onProfileProvisioningComplete(context, intent)
        Log.i(TAG, "Workdeck Panel Device Owner provisioning completed.")
    }

    override fun onLockTaskModeEntering(context: Context, intent: Intent, pkg: String) {
        super.onLockTaskModeEntering(context, intent, pkg)
        Log.i(TAG, "Entering kiosk lock-task mode for package=$pkg")
    }

    override fun onLockTaskModeExiting(context: Context, intent: Intent) {
        super.onLockTaskModeExiting(context, intent)
        Log.i(TAG, "Exiting kiosk lock-task mode.")
    }

    companion object {
        private const val TAG = "WorkdeckDeviceAdmin"

        fun componentName(context: Context): ComponentName =
            ComponentName(context.applicationContext, PanelDeviceAdminReceiver::class.java)
    }
}
