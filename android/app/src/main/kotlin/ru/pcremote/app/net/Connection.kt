package ru.pcremote.app.net

import okhttp3.HttpUrl.Companion.toHttpUrl

/** Connection parameters entered by the user or scanned from the pairing QR. */
data class ConnectionConfig(
    val host: String,
    val port: Int,
    val token: String = "",
    /** Lowercase hex SHA-256 of the server certificate; required for WSS. */
    val fingerprint: String = "",
    /** One-time code from the QR, used instead of a token while pairing. */
    val pairingCode: String = "",
    val secure: Boolean = true,
) {
    /** Builds the WebSocket endpoint. */
    fun url(): String = buildWebSocketUrl(host, port, secure)
}

const val DEFAULT_PORT: Int = 47800

private const val DEFAULT_PATH = "/ws"

/**
 * Normalizes user input and builds a WebSocket URL.
 *
 * Accepts a bare host, `host:port`, or a pasted `ws://`/`http://` URL. An IPv6
 * literal is wrapped in brackets when needed.
 *
 * @throws IllegalArgumentException for blank hosts, ports outside 1..65535
 *   or hosts that contain a path.
 */
fun buildWebSocketUrl(host: String, port: Int, secure: Boolean = true): String {
    require(host.isNotBlank()) { "host must not be blank" }
    require(port in 1..65535) { "port must be within 1..65535" }

    var hostPart = host.trim()
    for (prefix in listOf("wss://", "ws://", "https://", "http://")) {
        if (hostPart.startsWith(prefix, ignoreCase = true)) {
            hostPart = hostPart.removePrefix(prefix)
            break
        }
    }
    hostPart = hostPart.trimEnd('/')
    require(hostPart.isNotEmpty()) { "host must not be blank" }
    require(!hostPart.contains('/')) { "host must not contain a path" }

    val bracketed = hostPart.startsWith('[') && hostPart.endsWith(']')
    if (!bracketed) {
        val colonCount = hostPart.count { it == ':' }
        require(colonCount != 1) { "port must be passed separately" }
        if (colonCount >= 2) {
            hostPart = "[$hostPart]"
        }
    }

    val scheme = if (secure) "wss" else "ws"
    val url = "$scheme://$hostPart:$port$DEFAULT_PATH"
    // `toHttpUrl` rejects ws/wss, while Request.Builder accepts them. Validate
    // the same host/path with the equivalent HTTP scheme and return the
    // WebSocket URL unchanged.
    val validationUrl = if (secure) {
        "https://$hostPart:$port$DEFAULT_PATH"
    } else {
        "http://$hostPart:$port$DEFAULT_PATH"
    }
    val parsed = try {
        validationUrl.toHttpUrl()
    } catch (err: IllegalArgumentException) {
        throw IllegalArgumentException("invalid address: ${err.message}")
    }
    require(parsed.host.isNotEmpty()) { "host must not be blank" }
    require(parsed.encodedPath == DEFAULT_PATH && parsed.query == null && parsed.fragment == null) {
        "host must not contain a path, query or fragment"
    }
    require(parsed.port == port) { "port must be passed separately" }
    return url
}

/** High-level connection state shown by the UI. */
sealed interface ConnectionState {
    data object Disconnected : ConnectionState

    data object Connecting : ConnectionState

    data class Connected(val serverName: String, val os: String) : ConnectionState

    data class Failed(val reason: ConnectionFailure) : ConnectionState
}

/** Why a connection could not be established or was lost. */
sealed interface ConnectionFailure {
    data object Network : ConnectionFailure

    data object Unauthorized : ConnectionFailure

    /** The one-time pairing code was wrong, used or expired. */
    data object PairingRejected : ConnectionFailure

    data object UnsupportedVersion : ConnectionFailure

    data object RateLimited : ConnectionFailure

    data object TooManySessions : ConnectionFailure

    data object MessageTooLarge : ConnectionFailure

    data object Closed : ConnectionFailure

    /** The pinned certificate did not match the fingerprint from the QR. */
    data object Certificate : ConnectionFailure

    data object MissingFingerprint : ConnectionFailure

    data class InvalidAddress(val detail: String) : ConnectionFailure

    data class Protocol(val detail: String) : ConnectionFailure

    data class Server(val code: String, val message: String) : ConnectionFailure
}

/**
 * Maps a WebSocket close code to a user-visible failure.
 *
 * Codes follow the protocol document: 1009, 4400, 4401, 4429 and 4503 carry a
 * meaning; everything else is a generic close.
 */
fun failureForCloseCode(code: Int): ConnectionFailure = when (code) {
    1000 -> ConnectionFailure.Closed
    1009 -> ConnectionFailure.MessageTooLarge
    4400 -> ConnectionFailure.UnsupportedVersion
    4401 -> ConnectionFailure.Unauthorized
    4429 -> ConnectionFailure.RateLimited
    4503 -> ConnectionFailure.TooManySessions
    else -> ConnectionFailure.Closed
}
