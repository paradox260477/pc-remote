package ru.pcremote.app.net

/**
 * Retry schedule and failure policy for reconnect attempts.
 *
 * A dropped connection to a paired PC is retried with exponential backoff
 * starting at [initialDelayMs] and capped at [maxDelayMs]. Failures that a
 * retry cannot fix — a wrong token, a certificate that does not match the
 * pairing QR, an unsupported protocol — are reported to the user instead, so
 * the app does not hammer a server that will never accept it.
 */
class ReconnectBackoff(
    private val initialDelayMs: Long = 1_000,
    private val maxDelayMs: Long = 30_000,
) {
    init {
        require(initialDelayMs > 0) { "initial delay must be positive" }
        require(maxDelayMs >= initialDelayMs) { "max delay must not be below the initial delay" }
    }

    /** Delay before the given 1-based attempt: 1 s, 2 s, 4 s … capped. */
    fun delayMs(attempt: Int): Long {
        require(attempt >= 1) { "attempt must be at least 1" }
        var delay = initialDelayMs
        repeat(attempt - 1) {
            delay = (delay * 2).coerceAtMost(maxDelayMs)
        }
        return delay.coerceAtMost(maxDelayMs)
    }

    /** Whether the connection may be reopened after this failure. */
    fun shouldRetry(failure: ConnectionFailure): Boolean = when (failure) {
        // The PC is off, the Wi-Fi dropped, the server restarted or is busy
        // with other sessions: waiting and retrying is exactly what helps.
        ConnectionFailure.Network,
        ConnectionFailure.Closed,
        ConnectionFailure.TooManySessions,
        ConnectionFailure.RateLimited,
        -> true

        // Retrying cannot fix these: the pairing data itself is wrong or the
        // peer is not the PC the user paired with.
        ConnectionFailure.Certificate,
        ConnectionFailure.Unauthorized,
        ConnectionFailure.PairingRejected,
        ConnectionFailure.MissingFingerprint,
        ConnectionFailure.UnsupportedVersion,
        -> false

        // Anything else (protocol mismatch, bad address, server-side error) is
        // left to the user, who can read the message and decide.
        is ConnectionFailure.InvalidAddress,
        is ConnectionFailure.Protocol,
        is ConnectionFailure.Server,
        ConnectionFailure.MessageTooLarge,
        -> false
    }
}