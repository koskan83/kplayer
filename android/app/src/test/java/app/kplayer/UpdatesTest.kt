package app.kplayer

import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class UpdatesTest {
    @get:Rule val screen = createComposeRule()
    private val asked = mutableListOf<String>()
    private var costly = false
    private var newer: JSONObject? = JSONObject().put("version", "9.0.0").put("size", 62_300_000)
    private var file = CompletableDeferred("/x/kplayer-9.0.0.apk")

    private val updates = Updates(CoroutineScope(Dispatchers.Unconfined), { op, _ ->
        asked += op
        when (op) {
            "update_look" -> newer
            "update_fetch" -> file.await()
            else -> 0.5
        }
    }) { costly }

    @Test fun downloadsByItselfOnceADay() {
        updates.lookByItself(1000)
        assertEquals(Updates.State.Ready("9.0.0", "/x/kplayer-9.0.0.apk"), updates.state)
        updates.lookByItself(1000 + 48 * 60 * 60 * 1000L)
        assertEquals(listOf("update_look", "update_fetch"), asked)
    }

    @Test fun looksAgainAfterADay() {
        newer = null
        updates.lookByItself(1000)
        updates.lookByItself(2000)
        assertEquals(Updates.State.Newest, updates.state)
        assertEquals(1, asked.size)
        updates.lookByItself(1000 + 25 * 60 * 60 * 1000L)
        assertEquals(2, asked.size)
    }

    @Test fun asksBeforeADownloadThatCosts() {
        costly = true
        updates.look(0)
        assertEquals(Updates.State.Found("9.0.0", 63), updates.state)
        var installed: String? = null
        screen.setContent { Look { UpdateLine(updates) { installed = it } } }
        screen.onNodeWithText("Λήψη (63 MB)").performClick()
        screen.onNodeWithText("Εγκατάσταση").performClick()
        assertEquals("/x/kplayer-9.0.0.apk", installed)
        screen.onNodeWithText("Αργότερα").performClick()
        screen.onNodeWithText("Εγκατάσταση").assertDoesNotExist()
    }

    @Test fun saysWhatWentWrongAndTriesAgain() {
        file = CompletableDeferred<String>().apply { completeExceptionally(Problem("χωρίς δίκτυο")) }
        updates.look(0)
        assertEquals(Updates.State.Failed("χωρίς δίκτυο"), updates.state)
        file = CompletableDeferred("/x")
        updates.look(0)
        assertTrue(updates.state is Updates.State.Ready)
    }

    @Test fun onlyItsFolderIsGivenToTheInstaller() {
        // FileProvider does not know the paths of Windows; the checks on GitHub run on Linux.
        assumeTrue(File.separatorChar == '/')
        val app = RuntimeEnvironment.getApplication()
        val intent = installer(app, File(app.filesDir, "updates/kplayer-9.0.0.apk"))
        assertEquals("content://app.kplayer.updates/updates/kplayer-9.0.0.apk", intent.dataString)
        assertThrows(IllegalArgumentException::class.java) { installer(app, File(app.filesDir, "certificates.pem")) }
    }
}
