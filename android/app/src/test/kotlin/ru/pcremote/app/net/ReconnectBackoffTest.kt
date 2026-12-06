package ru.pcremote.app.net

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class ReconnectBackoffTest {
    private val backoff = ReconnectBackoff(initialDelayMs = 1_000, maxDelayMs = 30_000)

    @Test
    fun `delay doubles from one second and stops at the cap`() {
        val delays = (1..8).map(backoff::delayMs)
        assertEquals(
            listOf(1_000L, 2_000L, 4_000L, 8_000L, 16_000L, 30_000L, 30_000L, 30_000L),
            delays,
        )
    }

    @Test
    fun `transient network problems are retried`() {
        assertTrue(backoff.shouldRetry(ConnectionFailure.Network))
        assertTrue(backoff.shouldRetry(ConnectionFailure.Closed))
        assertTrue(backoff.shouldRetry(ConnectionFailure.TooManySessions))
        assertTrue(backoff.shouldRetry(ConnectionFailure.RateLimited))
    }

    @Test
    fun `certificate and token failures are permanent`() {
        assertFalse(backoff.shouldRetry(ConnectionFailure.Certificate))
        assertFalse(backoff.shouldRetry(ConnectionFailure.Unauthorized))
        assertFalse(backoff.shouldRetry(ConnectionFailure.PairingRejected))
        assertFalse(backoff.shouldRetry(ConnectionFailure.MissingFingerprint))
        assertFalse(backoff.shouldRetry(ConnectionFailure.UnsupportedVersion))
    }

    @Test
    fun `server and protocol errors are left to the user`() {
        assertFalse(backoff.shouldRetry(ConnectionFailure.Server("internal", "boom")))
        assertFalse(backoff.shouldRetry(ConnectionFailure.Protocol("bad frame")))
        assertFalse(backoff.shouldRetry(ConnectionFailure.InvalidAddress("no host")))
        assertFalse(backoff.shouldRetry(ConnectionFailure.MessageTooLarge))
    }
}
