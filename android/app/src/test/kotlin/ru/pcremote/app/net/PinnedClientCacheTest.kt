package ru.pcremote.app.net

import okhttp3.OkHttpClient
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotSame
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Test

class PinnedClientCacheTest {
    private val fingerprint = "ab".repeat(32)

    private class Recorder {
        var built = 0
        var lastFingerprint: String? = null

        fun factory(fingerprint: String): OkHttpClient {
            built += 1
            lastFingerprint = fingerprint
            return OkHttpClient()
        }
    }

    @Test
    fun `the same fingerprint reuses one client`() {
        val recorder = Recorder()
        val cache = PinnedClientCache(recorder::factory)

        val first = cache.get(fingerprint)
        val second = cache.get(fingerprint.uppercase())

        assertSame(first, second)
        assertEquals(1, recorder.built)
        assertEquals(fingerprint, recorder.lastFingerprint)
    }

    @Test
    fun `separators and case are normalized before caching`() {
        val recorder = Recorder()
        val cache = PinnedClientCache(recorder::factory)
        val colonized = fingerprint.uppercase().chunked(2).joinToString(":")

        assertSame(cache.get(fingerprint), cache.get(colonized))
        assertEquals(1, recorder.built)
    }

    @Test
    fun `a new fingerprint replaces the cached client`() {
        val recorder = Recorder()
        val cache = PinnedClientCache(recorder::factory)
        val first = cache.get(fingerprint)
        val second = cache.get("cd".repeat(32))

        assertNotSame(first, second)
        assertEquals(2, recorder.built)
    }
}
