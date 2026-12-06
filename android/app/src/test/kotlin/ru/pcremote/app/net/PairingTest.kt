package ru.pcremote.app.net

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class PairingTest {
    private val fingerprint = "a".repeat(64)

    @Test
    fun `pairing link is parsed`() {
        val info = parsePairingUri(
            "pcremote://pair?host=192.168.1.10&port=47800&fp=$fingerprint&code=123456",
        )
        assertEquals(PairingInfo("192.168.1.10", 47800, fingerprint, "123456"), info)
    }

    @Test
    fun `fingerprint separators and case are normalized`() {
        val upper = fingerprint.uppercase().chunked(2).joinToString(":")
        val info = parsePairingUri(
            "pcremote://pair?host=pc.local&port=5000&fp=$upper&code=000111",
        )
        assertEquals(fingerprint, info.fingerprint)
    }

    @Test
    fun `wrong scheme or host is rejected`() {
        assertThrows<IllegalArgumentException> {
            parsePairingUri("https://pair?host=pc&port=1&fp=$fingerprint&code=1")
        }
        assertThrows<IllegalArgumentException> {
            parsePairingUri("pcremote://other?host=pc&port=1&fp=$fingerprint&code=1")
        }
    }

    @Test
    fun `missing or invalid fields are rejected`() {
        val badHost = "pcremote://pair?port=47800&fp=$fingerprint&code=123456"
        val badPort = "pcremote://pair?host=pc&port=99999&fp=$fingerprint&code=123456"
        val badFp = "pcremote://pair?host=pc&port=47800&fp=abcd&code=123456"
        val badCode = "pcremote://pair?host=pc&port=47800&fp=$fingerprint"

        for (uri in listOf(badHost, badPort, badFp, badCode)) {
            assertThrows<IllegalArgumentException> { parsePairingUri(uri) }
        }
    }

    @Test
    fun `fingerprint helpers validate format`() {
        assertEquals(fingerprint, normalizeFingerprint(fingerprint.uppercase()))
        org.junit.jupiter.api.Assertions.assertTrue(isFingerprint(fingerprint))
        org.junit.jupiter.api.Assertions.assertFalse(isFingerprint("abcd"))
        org.junit.jupiter.api.Assertions.assertFalse(isFingerprint("z".repeat(64)))
    }
}