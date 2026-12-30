package app.kplayer

import android.content.ComponentName
import android.content.Intent
import android.content.IntentFilter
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
import org.junit.Assert.assertEquals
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

    private fun openYouTube() {
        down(4)
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        screen.waitUntil(5000) { screen.onAllNodesWithText("Κράτα το Πίσω για το μενού").fetchSemanticsNodes().isNotEmpty() }
        screen.mainClock.advanceTimeBy(1000)
        tab("YouTube").assertIsNotFocused()
    }

    /** In tests a page never gets a size by itself. */
    private fun sizePage(window: MainActivity) {
        fun find(view: View): WebView? = view as? WebView ?: (view as? ViewGroup)?.children?.firstNotNullOfOrNull(::find)
        find(window.window.decorView)?.run { right = 1736; bottom = 992 }
    }

    private fun tab(name: String) = screen.onNode(hasText(name) and hasClickAction() and !hasSetTextAction())
    private fun down(times: Int) = repeat(times) { press(KeyEvent.KEYCODE_DPAD_DOWN) }

    @Test fun fromYouTubeToTelevision() {
        tab("Jellyfin").assertIsFocused()
        // Συσκευή, Δίκτυο, Τηλεόραση, YouTube
        openYouTube()
        press(KeyEvent.KEYCODE_BACK, 12)
        tab("YouTube").assertIsFocused()
        press(KeyEvent.KEYCODE_DPAD_UP)
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        screen.onNodeWithText("Αναζήτηση καναλιού").assertExists()
        tab("Τηλεόραση").assertIsFocused()
    }

    @Test fun theLeftEdgeLeadsToTheMenu() {
        openYouTube()
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        picture("shell_pointer")
        tab("YouTube").assertIsNotFocused()
        var presses = 0
        while (!tab("YouTube").fetchSemanticsNode().config[SemanticsProperties.Focused] && presses < 200) {
            press(KeyEvent.KEYCODE_DPAD_LEFT)
            presses++
        }
        // From the middle, and one more at the edge.
        assertTrue("$presses", presses in 20..60)
        tab("YouTube").assertIsFocused()
        picture("shell_menu")
        // And in again.
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        tab("YouTube").assertIsNotFocused()
        press(KeyEvent.KEYCODE_BACK)
        tab("YouTube").assertIsFocused()
        press(KeyEvent.KEYCODE_BACK)
        screen.onNodeWithText("Αναζήτηση παντού").assertExists()
    }

    /** Its page does not play on a TV. */
    @Test fun netflixOpensItsOwnApp() {
        val app = RuntimeEnvironment.getApplication()
        val main = ComponentName("com.netflix.ninja", "com.netflix.ninja.MainActivity")
        // Without it, the shop.
        assertEquals(listOf("market://details?id=com.netflix.ninja"), ownAppIntents(app, Site.Netflix, Site.Netflix.home).map { it.dataString })
        shadowOf(app.packageManager).run {
            addActivityIfNotPresent(main)
            addIntentFilterForActivity(main, IntentFilter(Intent.ACTION_MAIN).apply { addCategory(Intent.CATEGORY_LEANBACK_LAUNCHER) })
        }
        down(5)
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        assertEquals(main, shadowOf(app).nextStartedActivity.component)
        tab("Netflix").assertIsFocused()
        screen.onNodeWithText("Κράτα το Πίσω για το μενού").assertDoesNotExist()

        val title = ownAppIntents(app, Site.Netflix, "https://www.netflix.com/title/80057281")
        assertEquals("http://www.netflix.com/title/80057281", title[0].dataString)
        assertEquals("30", title[0].getStringExtra("source"))
        assertEquals(2, title.size)
        assertEquals(1, ownAppIntents(app, Site.Netflix, Site.Netflix.search("a")).size)
        assertTrue(ownAppIntents(app, Site.Disney, Site.Disney.home).isEmpty())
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
