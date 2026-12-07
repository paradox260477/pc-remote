package ru.pcremote.app.net

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class ConnectionTest {
    @Test
    fun `bare host becomes a secure websocket url`() {
        assertEquals(
            "wss://192.168.1.10:47800/ws",
            buildWebSocketUrl("192.168.1.10", 47800),
        )
        assertEquals(
            "ws://192.168.1.10:47800/ws",
            buildWebSocketUrl("192.168.1.10", 47800, secure = false),
        )
    }

    @Test
    fun `pasted scheme and trailing slash are normalized`() {
        assertEquals(
            "ws://example.local:5000/ws",
            buildWebSocketUrl("http://example.local/", 5000, secure = false),
        )
        assertEquals(
            "wss://example.local:47800/ws",
            buildWebSocketUrl("wss://example.local", 47800, secure = true),
        )
    }

    @Test
    fun `ipv6 literals are bracketed once`() {
        assertEquals("ws://[::1]:47800/ws", buildWebSocketUrl("::1", 47800, secure = false))
        assertEquals("ws://[::1]:47800/ws", buildWebSocketUrl("[::1]", 47800, secure = false))
    }

    @Test
    fun `embedded port and paths are rejected`() {
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("192.168.1.10:47800", 47800) }
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("host/path", 47800) }
    }

    @Test
    fun `hosts OkHttp cannot parse are rejected before a socket opens`() {
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("bad host", 47800) }
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("host?x=1", 47800) }
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("host#fragment", 47800) }
    }

    @Test
    fun `blank host and bad port are rejected`() {
        assertThrows<IllegalArgumentException> { buildWebSocketUrl(" ", 47800) }
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("host", 0) }
        assertThrows<IllegalArgumentException> { buildWebSocketUrl("host", 65536) }
    }

    @Test
    fun `close codes map to failures`() {
        assertEquals(ConnectionFailure.Unauthorized, failureForCloseCode(4401))
        assertEquals(ConnectionFailure.UnsupportedVersion, failureForCloseCode(4400))
        assertEquals(ConnectionFailure.RateLimited, failureForCloseCode(4429))
        assertEquals(ConnectionFailure.TooManySessions, failureForCloseCode(4503))
        assertEquals(ConnectionFailure.MessageTooLarge, failureForCloseCode(1009))
        assertEquals(ConnectionFailure.Closed, failureForCloseCode(1000))
        assertEquals(ConnectionFailure.Closed, failureForCloseCode(4000))
    }
}
