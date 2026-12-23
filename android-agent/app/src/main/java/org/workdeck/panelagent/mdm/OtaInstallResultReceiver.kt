// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.mdm

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.util.Log
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow

data class OtaCommitEvent(
    val actionId: String,
    val status: Int,
    val succeeded: Boolean,
    val message: String,
)

/**
 * Receives asynchronous PackageInstaller.Session commit status callbacks for verified OTA installs.
 */
class OtaInstallResultReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != ACTION_INSTALL_RESULT) return
        val actionId = intent.getStringExtra(EXTRA_ACTION_ID).orEmpty()
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        val statusMessage = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE).orEmpty()

        val succeeded = status == PackageInstaller.STATUS_SUCCESS
        val summary = when (status) {
            PackageInstaller.STATUS_SUCCESS -> "Verified APK OTA installed successfully."
            PackageInstaller.STATUS_PENDING_USER_ACTION -> "Install requires user confirmation (panel is not Device Owner)."
            PackageInstaller.STATUS_FAILURE_ABORTED -> "Install aborted: $statusMessage"
            PackageInstaller.STATUS_FAILURE_BLOCKED -> "Install blocked by policy: $statusMessage"
            PackageInstaller.STATUS_FAILURE_CONFLICT -> "Package conflict: $statusMessage"
            PackageInstaller.STATUS_FAILURE_INCOMPATIBLE -> "APK incompatible with device: $statusMessage"
            PackageInstaller.STATUS_FAILURE_INVALID -> "Invalid APK archive: $statusMessage"
            PackageInstaller.STATUS_FAILURE_STORAGE -> "Insufficient storage for APK install: $statusMessage"
            else -> "Install failed (status=$status): $statusMessage"
        }

        Log.i(TAG, "OTA install commit status=$status actionId=$actionId detail=$summary")
        _events.tryEmit(
            OtaCommitEvent(
                actionId = actionId,
                status = status,
                succeeded = succeeded,
                message = summary,
            ),
        )
    }

    companion object {
        private const val TAG = "WorkdeckOtaResult"
        const val ACTION_INSTALL_RESULT = "org.workdeck.panelagent.action.OTA_INSTALL_RESULT"
        const val EXTRA_ACTION_ID = "extra_action_id"

        private val _events = MutableSharedFlow<OtaCommitEvent>(extraBufferCapacity = 8)
        val events: SharedFlow<OtaCommitEvent> = _events.asSharedFlow()
    }
}
