package ru.pcremote.app.ui

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class TouchpadMathTest {
    @Test
    fun `sub-pixel movement is accumulated`() {
        val move = MoveAccumulator(sensitivity = 1f)
        assertNull(move.add(0.4f, 0f))
        assertNull(move.add(0.4f, 0f))
        assertEquals(1 to 0, move.add(0.4f, 0f))
    }

    @Test
    fun `sensitivity scales movement`() {
        val move = MoveAccumulator(sensitivity = 2f)
        assertEquals(20 to -10, move.add(10f, -5f))
    }

    @Test
    fun `direction change cancels the remainder`() {
        val move = MoveAccumulator(sensitivity = 1f)
        assertNull(move.add(0.7f, 0.7f))
        assertNull(move.add(-0.7f, -0.7f))
        assertEquals(1 to 1, move.add(1f, 1f))
    }

    @Test
    fun `wheel emits whole notches and keeps the remainder`() {
        val wheel = WheelAccumulator(stepPx = 20f)
        assertEquals(0, wheel.add(5f))
        assertEquals(1, wheel.add(18f))
        assertEquals(-1, wheel.add(-25f))
        assertEquals(0, wheel.add(-5f))
    }

    @Test
    fun `wheel direction follows the finger`() {
        val wheel = WheelAccumulator(stepPx = 10f)
        assertEquals(2, wheel.add(25f))
        assertEquals(-3, wheel.add(-35f))
    }
}
