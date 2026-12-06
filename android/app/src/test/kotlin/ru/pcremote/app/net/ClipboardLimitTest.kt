package ru.pcremote.app.net

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertThrows
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

/** The clipboard cap is a byte budget, not a character count. */
class ClipboardLimitTest {
    @Test
    fun `cyrillic text of 1500 characters fits`() {
        val text = "Ж".repeat(1500)
        assertEquals(3000, jsonEscapedLen(text))
        encode(ClientCommand.ClipboardSet(text))
    }

    @Test
    fun `cjk and emoji text of 1500 characters is rejected`() {
        for (text in listOf("漢".repeat(1500), "😀".repeat(1500))) {
            assertTrue(jsonEscapedLen(text) > MAX_CLIPBOARD_BYTES)
            assertThrows(IllegalArgumentException::class.java) {
                encode(ClientCommand.ClipboardSet(text))
            }
        }
    }

    @Test
    fun `long text is clipped on a character boundary`() {
        val clipped = clipForClipboard("😀".repeat(2000))

        assertTrue(jsonEscapedLen(clipped) <= MAX_CLIPBOARD_BYTES)
        assertEquals(MAX_CLIPBOARD_BYTES / 4, clipped.codePointCount(0, clipped.length))
        assertTrue(clipped.all { it == '\uD83D' || it == '\uDE00' }, "whole emoji only")
        encode(ClientCommand.ClipboardSet(clipped))
    }

    @Test
    fun `short text is passed through untouched`() {
        assertEquals("привет", clipForClipboard("привет"))
    }

    @Test
    fun `escapes are counted like the server counts them`() {
        assertEquals(4, jsonEscapedLen("a\"b"))
        assertEquals(6, jsonEscapedLen("\u0001"))
        assertEquals(2, jsonEscapedLen("Ж"))
    }
}