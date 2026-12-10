package ru.pcremote.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.withTimeoutOrNull
import ru.pcremote.app.R
import ru.pcremote.app.net.MouseAction
import ru.pcremote.app.net.MouseButton
import kotlin.math.abs

/** Cursor movement multiplier applied to finger travel. */
private const val SENSITIVITY = 1.8f

/** Finger movement below this stays a tap. */
private val TAP_SLOP = 12.dp

/** Holding still for this long starts a left-button drag. */
private const val LONG_PRESS_MS = 350L

/** Two-finger travel per wheel notch. */
private val SCROLL_STEP = 22.dp

/**
 * Touch area for the remote pointer.
 *
 * Gestures:
 * - one finger moves the cursor;
 * - tap clicks the left button;
 * - hold still, then drag, drags with the left button held;
 * - two fingers scroll;
 * - two-finger tap clicks the right button.
 */
@Composable
fun Touchpad(
    onMove: (Int, Int) -> Unit,
    onButton: (MouseButton, MouseAction) -> Unit,
    onScroll: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = MaterialTheme.shapes.large
    Box(
        modifier = modifier
            .clip(shape)
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, shape)
            .pointerInput(Unit) {
                val move = MoveAccumulator(SENSITIVITY)
                val wheel = WheelAccumulator(SCROLL_STEP.toPx())
                val tapSlop = TAP_SLOP.toPx()

                awaitEachGesture {
                    move.reset()
                    wheel.reset()

                    val down = awaitFirstDown(requireUnconsumed = false)
                    down.consume()
                    var last = down.position
                    var travelled = 0f
                    var leftDown = false
                    var twoFingers = false
                    var scrollTravelled = 0f
                    var lastCentroid: Offset? = null

                    try {
                        while (true) {
                            // Arm the long-press timer only while a single finger is
                            // resting; any event (including movement) re-arms it.
                            val event = if (!leftDown && !twoFingers) {
                                withTimeoutOrNull(LONG_PRESS_MS) { awaitPointerEvent() }
                            } else {
                                awaitPointerEvent()
                            }

                            if (event == null) {
                                leftDown = true
                                onButton(MouseButton.Left, MouseAction.Down)
                                continue
                            }

                            val pressed = event.changes.filter { it.pressed }
                            if (pressed.isEmpty()) {
                                when {
                                    leftDown -> {
                                        onButton(MouseButton.Left, MouseAction.Up)
                                        leftDown = false
                                    }

                                    twoFingers -> if (scrollTravelled <= tapSlop) {
                                        onButton(MouseButton.Right, MouseAction.Click)
                                    }

                                    travelled <= tapSlop -> {
                                        onButton(MouseButton.Left, MouseAction.Click)
                                    }
                                }
                                break
                            }

                            if (pressed.size >= 2) {
                                // A second finger cancels click/drag and starts scrolling.
                                if (leftDown) {
                                    onButton(MouseButton.Left, MouseAction.Up)
                                    leftDown = false
                                }
                                twoFingers = true
                                val centroid = pressed.fold(Offset.Zero) { acc, change ->
                                    acc + change.position
                                } / pressed.size.toFloat()
                                lastCentroid?.let { previous ->
                                    val dy = centroid.y - previous.y
                                    scrollTravelled += abs(dy)
                                    val notches = wheel.add(dy)
                                    if (notches != 0) onScroll(notches)
                                }
                                lastCentroid = centroid
                                event.changes.forEach { it.consume() }
                                continue
                            }

                            if (twoFingers) {
                                // Wait until every finger is lifted; do not jump the
                                // cursor when one of the two fingers leaves first.
                                event.changes.forEach { it.consume() }
                                continue
                            }

                            val change = pressed.first()
                            val delta = change.position - last
                            last = change.position
                            travelled += delta.getDistance()

                            if (leftDown || travelled > tapSlop) {
                                move.add(delta.x, delta.y)?.let { (dx, dy) -> onMove(dx, dy) }
                            }
                            event.changes.forEach { it.consume() }
                        }
                    } finally {
                        // Never leave the left button held if the gesture is
                        // cancelled (screen disposed, pointer input restarted).
                        if (leftDown) onButton(MouseButton.Left, MouseAction.Up)
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = stringResource(R.string.touchpad_help),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(24.dp),
        )
    }
}
