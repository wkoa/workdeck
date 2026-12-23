// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import java.net.InetAddress
import java.net.URI

sealed interface UrlPolicyResult {
    data class Allowed(val normalizedUrl: String, val isTls: Boolean) : UrlPolicyResult
    data class Rejected(val code: String, val reason: String) : UrlPolicyResult
}

/**
 * Enforces Workdeck's transport security invariants for panel agent WebSocket and OTA URLs:
 * - Strict `wss://` (and `https://` for OTA) by default.
 * - Cleartext `ws://` permitted ONLY for loopback, or site-local/link-local addresses when
 *   `allowLocalDevCleartext` is explicitly enabled by the operator.
 * - ZERO query parameters (prevents leaking tokens in URLs or reverse-proxy logs).
 * - Strict `panel_id` charset validation (prevents path traversal in `/ws/agent/{panel_id}`).
 */
object AgentUrlPolicy {
    private val PANEL_ID_REGEX = Regex("^[A-Za-z0-9._-]{1,64}$")

    fun isValidPanelId(panelId: String): Boolean = PANEL_ID_REGEX.matches(panelId)

    fun buildAndValidateAgentWsUrl(
        serverBaseUrl: String,
        panelId: String,
        allowLocalDevCleartext: Boolean,
        hostClassifier: (String) -> Boolean = ::isLocalOrLoopbackHost,
    ): UrlPolicyResult {
        val cleanPanelId = panelId.trim()
        if (!isValidPanelId(cleanPanelId)) {
            return UrlPolicyResult.Rejected(
                code = "INVALID_PANEL_ID",
                reason = "Panel ID must be 1..64 characters of [A-Za-z0-9._-].",
            )
        }

        val raw = serverBaseUrl.trim()
        if (raw.isEmpty()) {
            return UrlPolicyResult.Rejected(
                code = "EMPTY_SERVER_URL",
                reason = "Server URL cannot be empty.",
            )
        }

        val uri = runCatching { URI(raw) }.getOrElse {
            return UrlPolicyResult.Rejected(
                code = "MALFORMED_URL",
                reason = "Malformed server URL.",
            )
        }

        if (!uri.rawQuery.isNullOrEmpty()) {
            return UrlPolicyResult.Rejected(
                code = "QUERY_PARAMETERS_FORBIDDEN",
                reason = "WebSocket URL must not contain query parameters; authenticate via first-frame AgentHello.",
            )
        }
        if (!uri.rawFragment.isNullOrEmpty() || !uri.rawUserInfo.isNullOrEmpty()) {
            return UrlPolicyResult.Rejected(
                code = "CREDENTIALS_OR_FRAGMENT_FORBIDDEN",
                reason = "WebSocket URL must not contain embedded userinfo or URL fragments.",
            )
        }

        val scheme = when (uri.scheme?.lowercase()) {
            "wss", "https" -> "wss"
            "ws", "http" -> "ws"
            else -> return UrlPolicyResult.Rejected(
                code = "UNSUPPORTED_SCHEME",
                reason = "Server URL must use wss:// (or ws:// for explicit local dev).",
            )
        }

        val host = uri.host?.trim()?.lowercase()
        if (host.isNullOrEmpty()) {
            return UrlPolicyResult.Rejected(
                code = "MISSING_HOST",
                reason = "Server URL must specify a host.",
            )
        }

        val isTls = scheme == "wss"
        if (!isTls) {
            val isLoopback = isLoopbackLiteral(host)
            val allowedLocal = isLoopback || (allowLocalDevCleartext && hostClassifier(host))
            if (!allowedLocal) {
                return UrlPolicyResult.Rejected(
                    code = "CLEARTEXT_WS_FORBIDDEN",
                    reason = "Cleartext ws:// is forbidden for non-loopback hosts. Use wss:// or enable local dev mode on a local network.",
                )
            }
        }

        val portPart = if (uri.port > 0) ":${uri.port}" else ""
        val hostPart = if (host.contains(':') && !host.startsWith('[')) "[$host]" else host
        val rawPath = (uri.rawPath ?: "").trimEnd('/')
        val expectedSuffix = "/ws/agent/$cleanPanelId"
        val finalPath = when {
            rawPath.endsWith(expectedSuffix) -> rawPath
            rawPath.endsWith("/ws/agent") -> "$rawPath/$cleanPanelId"
            rawPath.isEmpty() -> expectedSuffix
            else -> "$rawPath$expectedSuffix"
        }

        return UrlPolicyResult.Allowed(
            normalizedUrl = "$scheme://$hostPart$portPart$finalPath",
            isTls = isTls,
        )
    }

    fun validateOtaArtifactUrl(
        artifactUrl: String,
        allowLocalDevCleartext: Boolean,
    ): UrlPolicyResult {
        val raw = artifactUrl.trim()
        val uri = runCatching { URI(raw) }.getOrElse {
            return UrlPolicyResult.Rejected("MALFORMED_OTA_URL", "Malformed OTA artifact URL.")
        }
        if (!uri.rawUserInfo.isNullOrEmpty()) {
            return UrlPolicyResult.Rejected("OTA_USERINFO_FORBIDDEN", "OTA URL must not include userinfo.")
        }
        val scheme = uri.scheme?.lowercase()
        val host = uri.host?.lowercase().orEmpty()
        if (host.isEmpty()) {
            return UrlPolicyResult.Rejected("OTA_MISSING_HOST", "OTA URL must specify a host.")
        }
        return when (scheme) {
            "https" -> UrlPolicyResult.Allowed(raw, isTls = true)
            "http" -> {
                if (allowLocalDevCleartext && isLoopbackLiteral(host)) {
                    UrlPolicyResult.Allowed(raw, isTls = false)
                } else {
                    UrlPolicyResult.Rejected(
                        "OTA_HTTPS_REQUIRED",
                        "OTA APK download must use HTTPS.",
                    )
                }
            }
            else -> UrlPolicyResult.Rejected("OTA_UNSUPPORTED_SCHEME", "OTA URL must use https://.")
        }
    }

    internal fun isLoopbackLiteral(host: String): Boolean {
        val unbracketed = host.removePrefix("[").removeSuffix("]").lowercase()
        return unbracketed == "localhost" || unbracketed == "127.0.0.1" || unbracketed == "::1"
    }

    internal fun isLocalOrLoopbackHost(host: String): Boolean {
        if (isLoopbackLiteral(host)) return true
        return runCatching {
            val unbracketed = host.removePrefix("[").removeSuffix("]")
            val addresses = InetAddress.getAllByName(unbracketed)
            addresses.isNotEmpty() && addresses.all { addr ->
                addr.isLoopbackAddress || addr.isLinkLocalAddress || addr.isSiteLocalAddress
            }
        }.getOrDefault(false)
    }
}
