package app.kplayer

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import pretend.NoCore
import androidx.core.view.children
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

/** The whole window, with the keys of a remote. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = KPlayer::class, shadows = [NoCore::class], instrumentedPackages = ["app.kplayer"], qualifiers = "el-w960dp-h540dp-land-xhdpi-notouch-dpad")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ShellTest {
    @get:Rule val screen = createEmptyComposeRule()
    private lateinit var window: ActivityScenario<MainActivity>

    @Before fun open() {
        shadowOf(RuntimeEnvironment.getApplication().packageManager).setSystemFeature("android.software.leanback", true)
        Gadget.look(RuntimeEnvironment.getApplication())
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        window = ActivityScenario.launch(MainActivity::class.java)
        screen.waitForIdle()
    }

    @After fun close() {
        window.close()
        shadowOf(RuntimeEnvironment.getApplication().packageManager).setSystemFeature("android.software.leanback", false)
        Gadget.look(RuntimeEnvironment.getApplication())
    }

    private fun press(key: Int, repeats: Int = 0) {
        window.onActivity {
            sizePage(it)
            for (i in 0..repeats) it.window.decorView.dispatchKeyEvent(KeyEvent(0, i * 50L, KeyEvent.ACTION_DOWN, key, i))
            it.window.decorView.dispatchKeyEvent(KeyEvent(0, repeats * 50L, KeyEvent.ACTION_UP, key, 0))
        }
        screen.waitForIdle()
    }

    /** For looking at, when a folder has been given. */
    private fun picture(name: String) {
        val folder = File(System.getProperty("kplayer.pictures") ?: return).apply { mkdirs() }
        window.onActivity {
            val view = it.window.decorView
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            view.draw(Canvas(bitmap))
            File(folder, "$name.png").outputStream().use { out -> bitmap.compress(Bitmap.CompressFormat.PNG, 90, out) }
        }
    }

    private fun openNetflix() {
        down(5)
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        screen.waitUntil(5000) { screen.onAllNodesWithText("Κράτα το Πίσω για το μενού").fetchSemanticsNodes().isNotEmpty() }
        screen.mainClock.advanceTimeBy(1000)
        tab("Netflix").assertIsNotFocused()
    }

    /** In tests a page never gets a size by itself. */
    private fun sizePage(window: MainActivity) {
        fun find(view: View): WebView? = view as? WebView ?: (view as? ViewGroup)?.children?.firstNotNullOfOrNull(::find)
        find(window.window.decorView)?.run { right = 1736; bottom = 992 }
    }

    private fun tab(name: String) = screen.onNode(hasText(name) and hasClickAction() and !hasSetTextAction())
    private fun down(times: Int) = repeat(times) { press(KeyEvent.KEYCODE_DPAD_DOWN) }

    @Test fun fromNetflixToTelevision() {
        tab("Jellyfin").assertIsFocused()
        // Συσκευή, Δίκτυο, Τηλεόραση, YouTube, Netflix
        openNetflix()
        press(KeyEvent.KEYCODE_BACK, 12)
        tab("Netflix").assertIsFocused()
        repeat(2) { press(KeyEvent.KEYCODE_DPAD_UP) }
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        screen.onNodeWithText("Αναζήτηση καναλιού").assertExists()
        tab("Τηλεόραση").assertIsFocused()
    }

    @Test fun theLeftEdgeLeadsToTheMenu() {
        openNetflix()
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        picture("shell_pointer")
        tab("Netflix").assertIsNotFocused()
        var presses = 0
        while (!tab("Netflix").fetchSemanticsNode().config[SemanticsProperties.Focused] && presses < 200) {
            press(KeyEvent.KEYCODE_DPAD_LEFT)
            presses++
        }
        // From the middle, and one more at the edge.
        assertTrue("$presses", presses in 20..60)
        tab("Netflix").assertIsFocused()
        picture("shell_menu")
        // And in again.
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        tab("Netflix").assertIsNotFocused()
        press(KeyEvent.KEYCODE_BACK)
        tab("Netflix").assertIsFocused()
        press(KeyEvent.KEYCODE_BACK)
        screen.onNodeWithText("Αναζήτηση παντού").assertExists()
    }

    @Test fun backLeadsToTheMenu() {
        down(2)
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        tab("Δίκτυο").assertIsFocused()
        press(KeyEvent.KEYCODE_DPAD_RIGHT)
        tab("Δίκτυο").assertIsNotFocused()
        tab("Προσθήκη").assertIsFocused()
        press(KeyEvent.KEYCODE_BACK)
        tab("Δίκτυο").assertIsFocused()
        press(KeyEvent.KEYCODE_BACK)
        tab("Δίκτυο").assertExists()
        screen.onNodeWithText("Αναζήτηση παντού").assertExists()
    }
}
