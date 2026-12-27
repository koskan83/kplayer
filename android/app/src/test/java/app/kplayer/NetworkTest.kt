package app.kplayer

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import org.junit.Assert.*
import org.junit.Assume.assumeNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class NetworkTest {
    @get:Rule val screen = createComposeRule()

    @Test fun understandsAddresses() {
        for (typed in listOf("\\\\NAS\\My Video", "nas/My Video/", "smb://nas/My Video", " //nas//My Video ")) assertEquals(typed, "smb://nas/My Video/", cleanAddress(typed))
        assertEquals("smb://192.168.1.10:4450/", cleanAddress("192.168.1.10:4450"))
        assertEquals("smb://[fe80::1]/α/", cleanAddress("[fe80::1]/α"))
        for (typed in listOf("", "\\\\", "http://nas/x", "me:secret@nas/x", "nas/../x", "my nas/x")) assertNull(typed, cleanAddress(typed))
        assertEquals("My Video", netName("smb://nas/My Video/"))
    }

    @Test fun findsSubtitlesOfAVideo() {
        assertEquals("el", subtitleLanguage("Film.mkv", "Film.el.srt"))
        assertEquals("eng", subtitleLanguage("Film.mkv", "film.forced.ENG.ass"))
        assertEquals("", subtitleLanguage("Film.mkv", "Film.srt"))
        for (other in listOf("Film 2.txt", "Films.srt", "Other.srt", "Film.mkv")) assertNull(other, subtitleLanguage("Film.mkv", other))
        assertTrue(isVideo("a.MKV") && !isVideo("mkv") && !isVideo("a.srt"))
    }

    @Test fun opensFoldersAndPlays() {
        val store = Store(RuntimeEnvironment.getApplication())
        val videos = listOf("E1.mkv", "E2.mkv").map { NetFile("smb://nas/video/Σειρά/$it", 5_000_000, 0) }
        val net = Network(store) { place, address ->
            if (place.password != "right") throw Problem("Λάθος κωδικός")
            if (address.endsWith("Σειρά/")) Inside(emptyList(), videos) else Inside(listOf(NetFolder("smb://nas/video/Σειρά/")), emptyList())
        }
        var played: Watch? = null
        var hidden by mutableStateOf(emptySet<String>())
        screen.setContent { Look { NetworkView(net, store, hidden, hidden, 0, { hidden = toggled(hidden, it) }) { played = it } } }
        screen.onNodeWithText("Προσθήκη").performClick()
        screen.onNodeWithText("Διεύθυνση", substring = true).performTextReplacement("\\\\nas\\video")
        screen.onNodeWithText("Όνομα χρήστη", substring = true).performTextReplacement("me")
        screen.onNodeWithText("Κωδικός").performTextReplacement("wrong")
        screen.onNodeWithText("Σύνδεση").performClick()
        screen.waitUntil(5000) { screen.onAllNodesWithText("Λάθος κωδικός").fetchSemanticsNodes().isNotEmpty() }
        assertTrue(net.places.isEmpty())
        screen.onNodeWithText("Κωδικός").performTextReplacement("right")
        screen.onNodeWithText("Σύνδεση").performClick()
        screen.waitUntil(5000) { net.places.isNotEmpty() }
        screen.onNodeWithText("video").performClick()
        screen.waitUntil(5000) { screen.onAllNodesWithText("Σειρά").fetchSemanticsNodes().isNotEmpty() }
        screen.onNodeWithText("Σειρά").performClick()
        screen.waitUntil(5000) { screen.onAllNodesWithText("5 MB").fetchSemanticsNodes().size == 2 }
        screen.onAllNodesWithText("5 MB")[1].performClick()
        assertEquals(videos[1], (played as Watch.Network).file)
        screen.runOnIdle { net.back(); net.back() }
        screen.onNodeWithText("video").assertExists()
        screen.runOnIdle { hidden = setOf("smb://nas/video/") }
        screen.onNodeWithText("video").assertDoesNotExist()
    }

    /** Talks to a real server, when there is one: address, name and password with bars between.
     *  It has the same folder as `open` for guests. */
    @Test fun readsFromAServer() {
        val given = System.getProperty("kplayer.smb")
        assumeNotNull(given)
        val (address, user, password) = given!!.split('|')
        val place = NetPlace(address, user, password)
        val whole = "smb://" + address.substringAfter("//").substringBefore('/') + "/"
        assertThrows(Problem::class.java) { Smb.list(place, whole) }
        // The same folder again, for guests.
        assertEquals(1, Smb.list(NetPlace(whole + "open/", "", ""), whole + "open/").videos.size)
        val inside = Smb.list(place, address)
        assertEquals(listOf("Σειρά 2", "Σειρά 10"), inside.folders.map { it.name })
        val video = inside.videos.single()
        val real = File(System.getProperty("kplayer.smb.folder")!!, video.name).readBytes()
        assertEquals(real.size.toLong(), video.size)
        SmbReader(place, video.address).use { reader ->
            assertEquals(video.size, reader.size)
            val random = java.util.Random(1)
            repeat(60) {
                val (from, count) = random.nextInt(real.size) to 1 + random.nextInt(3_000_000)
                val got = ByteArray(count)
                val n = reader.read(from.toLong(), got, 0, count)
                assertEquals(minOf(count, real.size - from), n)
                assertArrayEquals(real.copyOfRange(from, from + n), got.copyOf(n))
            }
            assertEquals(0, reader.read(reader.size, ByteArray(9), 0, 9))
        }
        val subs = Smb.subtitles(RuntimeEnvironment.getApplication(), place, video)
        assertEquals(listOf("el"), subs.map { it.second })
        assertTrue(subs[0].first.readText().contains("Γεια"))
        fun why(what: () -> Unit) = assertThrows(Problem::class.java) { what() }.message!!
        why { Smb.list(NetPlace(address, user, "no"), address) }.let { assertTrue(it, "κωδικός" in it) }
        why { Smb.list(place, address + "missing/") }.let { assertTrue(it, "υπάρχει" in it) }
        why { Smb.list(place, "smb://127.0.0.1:9/x/") }.let { assertTrue(it, "απαντά" in it) }
    }

    /** What a computer shares with guests. */
    @Test fun listsWhatIsShared() {
        val host = System.getProperty("kplayer.smb.guest")
        assumeNotNull(host)
        val address = cleanAddress(host!!)!!
        val shares = Smb.list(NetPlace(address, "", ""), address).folders.map { it.name }
        assertTrue(shares.isNotEmpty() && shares.none { it.endsWith('$') })
    }
}
