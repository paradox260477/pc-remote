package ru.pcremote.app.net

import java.net.URI
import java.net.URLDecoder

/**
 * Contents of a `pcremote://pair` QR code shown by the server.
 *
 * `pcremote://pair?host=192.168.1.10&port=47800&fp=<sha256>&code=ABCD2345`
 */
data class PairingInfo(
    val host: String,
    val port: Int,
    val fingerprint: String,
    val code: String,
)

/**
 * Parses and validates a pairing URI.
 *
 * @throws IllegalArgumentException when the URI is not a `pcremote://pair`
 *   link or a required field is missing or invalid.
 */
fun parsePairingUri(uri: String): PairingInfo {
    val parsed = try {
        URI(uri.trim())
    } catch (err: Exception) {
        throw IllegalArgumentException("invalid pairing link: ${err.message}")
    }
    require(parsed.scheme.equals("pcremote", ignoreCase = true)) {
        "not a pcremote link"
    }
    require(parsed.host.equals("pair", ignoreCase = true)) {
        "not a pairing link"
    }

    val params = parsed.rawQuery.orEmpty()
        .split('&')
        .filter { it.isNotEmpty() }
        .associate { pair ->
            val separator = pair.indexOf('=')
            if (separator < 0) pair to "" else {
                decode(pair.substring(0, separator)) to decode(pair.substring(separator + 1))
            }
        }

    val host = params["host"].orEmpty().trim()
    require(host.isNotEmpty()) { "pairing link has no host" }

    val port = params["port"]?.toIntOrNull()
    require(port != null && port in 1..65535) { "pairing link has an invalid port" }

    val fingerprint = normalizeFingerprint(params["fp"].orEmpty())
    require(isFingerprint(fingerprint)) { "pairing link has an invalid fingerprint" }

    val code = params["code"].orEmpty().trim()
    require(code.isNotEmpty()) { "pairing link has no code" }

    return PairingInfo(host, port, fingerprint, code)
}

private fun decode(value: String): String = try {
    URLDecoder.decode(value, "UTF-8")
} catch (_: IllegalArgumentException) {
    value
}