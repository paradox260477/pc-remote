package ru.pcremote.app.ui

import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import ru.pcremote.app.net.MouseAction
import ru.pcremote.app.net.MouseButton

/**
 * On-device gesture tests. ADB can only inject one finger, so multi-touch
 * behaviour is verified here through Compose's touch injection.
 */
@RunWith(AndroidJUnit4::class)
class TouchpadGestureTest {
    @get:Rule
    val compose = createComposeRule()

    private val moves = mutableListOf<Pair<Int, Int>>()
    private val buttons = mutableListOf<Pair<MouseButton, MouseAction>>()
    private val scrolls = mutableListOf<Int>()

    private fun showTouchpad() {
        compose.setContent {
            MaterialTheme {
                Touchpad(
                    onMove = { dx, dy -> moves += dx to dy },
                    onButton = { button, action -> buttons += button to action },
                    onScroll = { scrolls += it },
                    modifier = Modifier
                        .size(320.dp)
                        .testTag(PAD),
                )
            }
        }
        compose.waitForIdle()
    }

    @Test
    fun oneFingerSwipeMovesPointer() {
        showTouchpad()

        compose.onNodeWithTag(PAD).performTouchInput {
            down(center)
            moveBy(Offset(120f, 0f))
            up()
        }

        compose.runOnIdle {
            assertTrue("expected cursor movement, got $moves", moves.sumOf { it.first } > 0)
            assertTrue("a swipe must not click", buttons.isEmpty())
        }
    }

    @Test
    fun tapClicksLeftButton() {
        showTouchpad()

        compose.onNodeWithTag(PAD).performTouchInput { click(center) }

        compose.runOnIdle {
            assertEquals(
                listOf(MouseButton.Left to MouseAction.Click),
                buttons,
            )
        }
    }

    @Test
    fun twoFingerSwipeScrolls() {
        showTouchpad()

        compose.onNodeWithTag(PAD).performTouchInput {
            down(0, center)
            down(1, center + Offset(0f, 60f))
            repeat(6) {
                moveBy(0, Offset(0f, 30f))
                moveBy(1, Offset(0f, 30f))
            }
            up(0)
            up(1)
        }

        compose.runOnIdle {
            assertTrue("expected scroll events, got $scrolls", scrolls.isNotEmpty())
            assertTrue("downward swipe must scroll up, got $scrolls", scrolls.sum() > 0)
            assertTrue("scrolling must not click", buttons.isEmpty())
        }
    }

    @Test
    fun twoFingerTapClicksRightButton() {
        showTouchpad()

        compose.onNodeWithTag(PAD).performTouchInput {
            down(0, center)
            down(1, center + Offset(0f, 60f))
            up(0)
            up(1)
        }

        compose.runOnIdle {
            assertEquals(
                listOf(MouseButton.Right to MouseAction.Click),
                buttons,
            )
        }
    }

    private companion object {
        const val PAD = "touchpad"
    }
}
