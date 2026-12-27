package app.kplayer

import android.app.Application
import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class HiddenTest {
    @get:Rule val screen = createComposeRule()
    private var time = 0L
    private val saved = RuntimeEnvironment.getApplication().getSharedPreferences("lock", Context.MODE_PRIVATE)
    private fun lock() = Lock(saved) { time }

    private fun type(field: String, pin: String) = screen.onNodeWithTag(field).performTextReplacement(pin)
    private fun press(text: String) = screen.onNodeWithText(text).performClick()
    private fun wait(text: String) = screen.waitUntilAtLeastOneExists(hasText(text, substring = true), 10_000)

    @Test fun onlyTheNumberOpensWhatIsHidden() {
        val lock = lock()
        var opened = ""
        var hidden by mutableStateOf(setOf("Camera", "Viber"))
        screen.setContent { HiddenButton(hidden.map { name -> Hidden(name, { opened = name }) { hidden = toggled(hidden, name) } }, lock) }
        // The first time it is chosen, twice the same.
        press("Κρυμμένοι φάκελοι (2)")
        type("PIN", "1234")
        type("Ξανά το PIN", "1235")
        press("Εντάξει")
        screen.onNodeWithText("δεν είναι ίδια", substring = true).assertIsDisplayed()
        type("Ξανά το PIN", "1234")
        press("Εντάξει")
        wait("Camera")
        press("Κλείσιμο")
        press("Κλείδωμα")
        // Afterwards it is asked for, and nothing is named before.
        press("Κρυμμένοι φάκελοι (2)")
        type("PIN", "9999")
        press("Εντάξει")
        wait("Λάθος PIN")
        screen.onNodeWithText("Camera").assertDoesNotExist()
        type("PIN", "1234")
        press("Εντάξει")
        wait("Camera")
        screen.onAllNodesWithText("Εμφάνιση σε όλους")[1].performClick()
        screen.runOnIdle { assertEquals(setOf("Camera"), hidden) }
        press("Άνοιγμα")
        screen.runOnIdle { assertEquals("Camera", opened) }
        // Leaving the app closes the list as well.
        press("Κρυμμένοι φάκελοι (1)")
        screen.onNodeWithText("Camera").assertIsDisplayed()
        screen.runOnIdle { lock.close() }
        screen.onNodeWithText("Camera").assertDoesNotExist()
        screen.onNodeWithText("Κλείδωμα").assertDoesNotExist()
    }

    @Test fun hidingAsksForANumberOnce() {
        val lock = lock()
        var hidden by mutableStateOf(false)
        screen.setContent { HideButton(lock, hidden) { hidden = !hidden } }
        press("Απόκρυψη")
        press("Άκυρο")
        screen.runOnIdle { assertFalse(hidden) }
        press("Απόκρυψη")
        type("PIN", "1234")
        type("Ξανά το PIN", "1234")
        press("Εντάξει")
        screen.waitUntil(10_000) { hidden }
        assertFalse(lock.open)
        press("Εμφάνιση σε όλους")
        press("Απόκρυψη")
        screen.runOnIdle { assertTrue(hidden) }
    }

    @Test fun guessingTakesLong() = runBlocking {
        lock().choose("1234")
        var closed = 0
        var lock = lock()
        assertTrue(lock.chosen)
        repeat(5) { assertEquals("Λάθος PIN.", lock.unlock("0000")) }
        assertTrue(lock.unlock("1234")!!.contains("30 δευτερόλεπτα"))
        // The app was started again.
        time += 10_000
        lock = lock()
        lock.closed = { closed++ }
        assertTrue(lock.unlock("1234")!!.contains("30 δευτερόλεπτα"))
        time += 30_000
        assertNull(lock.unlock("1234"))
        lock.close()
        lock.close()
        assertEquals(1, closed)
        assertFalse(lock.open)
        assertFalse(saved.all.values.any { "1234" in it.toString() })
    }
}
