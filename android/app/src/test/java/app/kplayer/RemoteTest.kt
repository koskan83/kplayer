package app.kplayer

import android.app.Application
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.platform.app.InstrumentationRegistry
import dev.jdtech.mpv.MPVLib
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** With the arrows of a remote, and nothing else. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class, qualifiers = "el-w960dp-h540dp-land-xhdpi-notouch-dpad")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class RemoteTest {
    // Before the rule opens the window.
    init { InstrumentationRegistry.getInstrumentation().setInTouchMode(false) }

    @get:Rule val screen = createAndroidComposeRule<ComponentActivity>()

    private fun features(on: Boolean) {
        val app = RuntimeEnvironment.getApplication()
        shadowOf(app.packageManager).setSystemFeature("android.software.leanback", on)
        Gadget.look(app)
    }

    @Before fun television() { features(true); assertTrue(byRemote) }
    @After fun phone() { features(false); assertFalse(byRemote) }

    private fun press(key: Key) = screen.onAllNodes(isRoot())[0].performKeyInput { pressKey(key) }

    @Test fun slidersLetGo() {
        val start = FocusRequester()
        var moved = 0
        screen.setContent {
            Look {
                Column {
                    Button({}, Modifier.fillMaxWidth().focusRequester(start).testTag("above")) { Text("a") }
                    Slider(0.5f, {}, Modifier.testTag("slider").letsGo { moved += if (it) 1 else -10 })
                    Button({}, Modifier.fillMaxWidth().testTag("below")) { Text("b") }
                }
            }
        }
        screen.runOnIdle { start.requestFocus() }
        press(Key.DirectionDown)
        press(Key.DirectionRight)
        press(Key.DirectionLeft)
        screen.runOnIdle { assertEquals(-9, moved) }
        press(Key.DirectionDown)
        screen.onNodeWithTag("below").assertIsFocused()
        press(Key.DirectionUp)
        press(Key.DirectionUp)
        screen.onNodeWithTag("above").assertIsFocused()
    }

    @Test fun throughThePlayer() {
        val stage = Pretend(Watch.Remote("1", "a")).apply {
            player.eventProperty("duration", 3600.0)
            player.eventProperty("time-pos", 600.0)
            player.event(MPVLib.MpvEvent.MPV_EVENT_PLAYBACK_RESTART)
        }
        assertTrue(stage.hud.byKeys)
        screen.setContent { Look { PlayerView(stage) } }
        val line = screen.onNodeWithContentDescription("Θέση στο βίντεο")
        screen.onNodeWithContentDescription("Παύση").assertIsFocused()
        press(Key.DirectionDown)
        line.assertIsFocused()
        press(Key.DirectionRight)
        screen.runOnIdle { assertEquals(stage.store.jumpSeconds, stage.hud.jump?.seconds) }
        press(Key.DirectionDown)
        line.assertIsNotFocused()
        press(Key.DirectionUp)
        line.assertIsFocused()
        press(Key.DirectionUp)
        screen.onNodeWithContentDescription("Παύση").assertIsFocused()
        // Something in a panel has the focus at once.
        screen.runOnIdle { stage.hud.panel = Panel.Speed }
        screen.onNodeWithContentDescription("Ταχύτητα").assertIsFocused()
        screen.runOnUiThread { screen.activity.onBackPressedDispatcher.onBackPressed() }
        screen.runOnIdle { assertNull(stage.hud.panel); assertTrue(stage.hud.controls) }
        screen.runOnUiThread { screen.activity.onBackPressedDispatcher.onBackPressed() }
        screen.runOnIdle { assertFalse(stage.hud.controls); assertFalse(screen.activity.isFinishing) }
    }

    @Test fun fieldsWaitForOk() {
        val start = FocusRequester()
        screen.setContent {
            Look {
                Column {
                    Button({}, Modifier.focusRequester(start)) { Text("a") }
                    Typing { OutlinedTextField("", {}, it.testTag("field")) }
                    Button({}, Modifier.testTag("below")) { Text("b") }
                }
            }
        }
        screen.runOnIdle { start.requestFocus() }
        press(Key.DirectionDown)
        screen.onNodeWithTag("field").assertIsNotFocused()
        press(Key.DirectionCenter)
        screen.onNodeWithTag("field").assertIsFocused()
        press(Key.DirectionDown)
        screen.onNodeWithTag("below").assertIsFocused()
        screen.onNodeWithTag("field").assertIsNotFocused()
    }

    @Test fun comesBackToWhatHadTheFocus() {
        val trail = Trail().apply { last = "b" }
        screen.setContent {
            androidx.compose.runtime.CompositionLocalProvider(LocalTrail provides trail) {
                Column { for (name in listOf("a", "b", "c")) Button({}, Modifier.remembered(name, name == "a").testTag(name)) { Text(name) } }
            }
        }
        screen.runOnIdle { trail.wanted = true }
        screen.onNodeWithTag("b").assertIsFocused()
    }

    @Test fun pointerPressesAndLeaves() {
        val touched = mutableListOf<Triple<Int, Float, Float>>()
        lateinit var page: View
        screen.runOnUiThread {
            page = object : View(screen.activity) {
                override fun onTouchEvent(event: MotionEvent): Boolean { touched += Triple(event.action, event.x, event.y); return true }
            }
            screen.activity.setContentView(FrameLayout(screen.activity).apply { addView(page, 800, 400) })
        }
        screen.waitForIdle()
        screen.runOnUiThread {
            val pointer = Pointer(screen.activity)
            val left = mutableListOf<Int>()
            fun key(code: Int) = listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP).forEach { pointer.key(KeyEvent(it, code), page) { left += it; true } }
            assertEquals(800, page.width)
            key(KeyEvent.KEYCODE_DPAD_CENTER)
            assertEquals(Triple(MotionEvent.ACTION_DOWN, 400f, 200f), touched.first())
            assertTrue(pointer.visible)
            key(KeyEvent.KEYCODE_DPAD_RIGHT)
            key(KeyEvent.KEYCODE_DPAD_CENTER)
            assertEquals(416f, touched.last().second)
            repeat(26) { key(KeyEvent.KEYCODE_DPAD_LEFT) }
            assertEquals(emptyList<Int>(), left)
            key(KeyEvent.KEYCODE_DPAD_LEFT)
            assertEquals(listOf(KeyEvent.KEYCODE_DPAD_LEFT), left)
            pointer.rest()
            assertFalse(pointer.visible)
        }
        assertTrue(pointerSpeed(0) < pointerSpeed(500) && pointerSpeed(900) == pointerSpeed(9000))
    }
}
