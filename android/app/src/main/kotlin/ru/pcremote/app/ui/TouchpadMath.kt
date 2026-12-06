package ru.pcremote.app.ui

/**
 * Converts fractional touch deltas into whole cursor pixels.
 *
 * Touch events arrive at screen refresh rate, often faster than one pixel of
 * movement. Keeping the remainder avoids the pointer feeling sluggish and
 * guarantees that a direction change is not lost.
 */
class MoveAccumulator(private val sensitivity: Float) {
    private var restX = 0f
    private var restY = 0f

    /** Returns a whole-pixel delta, or `null` when the movement is below 1 px. */
    fun add(dx: Float, dy: Float): Pair<Int, Int>? {
        restX += dx * sensitivity
        restY += dy * sensitivity
        val stepX = restX.toInt()
        val stepY = restY.toInt()
        if (stepX == 0 && stepY == 0) return null
        restX -= stepX
        restY -= stepY
        return stepX to stepY
    }

    fun reset() {
        restX = 0f
        restY = 0f
    }
}

/**
 * Converts a two-finger swipe into wheel notches of [stepPx] pixels each.
 *
 * The sign follows the finger: a downward swipe produces a positive wheel
 * delta (scroll up), matching the protocol's "positive dy scrolls up".
 */
class WheelAccumulator(private val stepPx: Float) {
    private var rest = 0f

    /** Returns the number of whole notches to send, possibly zero. */
    fun add(dyPx: Float): Int {
        rest += dyPx
        val notches = (rest / stepPx).toInt()
        rest -= notches * stepPx
        return notches
    }

    fun reset() {
        rest = 0f
    }
}
