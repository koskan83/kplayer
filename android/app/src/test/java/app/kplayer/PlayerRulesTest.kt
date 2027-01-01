package app.kplayer

import android.app.Application
import android.view.KeyEvent
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

/** With Robolectric only for JSON and the settings, which are parts of Android. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PlayerRulesTest {
    @Test fun aDragKeepsItsDirection() {
        assertNull(wayOf(5f, 5f, 18f))
        assertEquals(Way.Sideways, wayOf(-20f, 6f, 18f))
        assertEquals(Way.Upright, wayOf(6f, 20f, 18f))
        assertTrue(nearEdge(10f, 100f, 640, 360, 24f) && nearEdge(100f, 350f, 640, 360, 24f))
        assertFalse(nearEdge(100f, 100f, 640, 360, 24f))
        assertEquals(listOf(Side.Left, Side.Middle, Side.Right), listOf(10f, 320f, 600f).map { sideOf(it, 640) })
    }

    @Test fun aQuickFingerGoesFarther() {
        // The whole width in two seconds, and then in a quarter of one.
        val slow = SeekDrag(100.0, 7200.0)
        repeat(100) { slow.move(0.01, 20) }
        assertEquals(190.0, slow.target, 0.5)
        val quick = SeekDrag(100.0, 7200.0)
        repeat(10) { quick.move(0.1, 25) }
        assertTrue("${quick.target}", quick.target in 300.0..460.0)
        // Never outside the video, and back from there at once.
        val end = SeekDrag(10.0, 60.0)
        repeat(100) { end.move(0.02, 40) }
        assertEquals(60.0, end.target, 0.0)
        assertTrue(end.move(-0.01, 20) < 60)
        assertEquals("+0:35  [12:34]", seekText(719.0, 754.0))
        assertEquals("−1:00  [0:05]", seekText(65.0, 5.0))
    }

    @Test fun tellsAnEndFromALostConnection() {
        fun outcome(at: Double): Pair<Rescue.Is, Int> {
            val rescue = Rescue().apply { begin(at) }
            var (now, tries) = 5000L to 0
            while (true) {
                when (val found = rescue.end(1000.0, now)) {
                    Rescue.Is.Again -> tries++
                    Rescue.Is.Lost -> {}
                    else -> return found to tries
                }
                now += 500
            }
        }
        assertEquals(Rescue.Is.Ended to 0, outcome(995.0))
        assertEquals(Rescue.Is.Ended to 2, outcome(960.0))
        assertEquals(Rescue.Is.GaveUp to 8, outcome(300.0))
        assertEquals(Rescue.Is.Ended, Rescue().apply { begin(300.0) }.end(0.0, 0))

        val rescue = Rescue().apply { begin(300.0) }
        rescue.end(1000.0, 0)
        // The picture from the very end is no place on the way.
        assertFalse(rescue.at(999.9, 1000.0, false) || rescue.at(301.0, 1000.0, false))
        assertEquals(300.0, rescue.last, 0.0)
        assertTrue(rescue.at(600.0, 1000.0, true))
        assertEquals(Rescue.Is.Again, rescue.end(1000.0, 1))
        assertTrue(rescue.at(602.5, 1000.0, false) && rescue.at(603.0, 1000.0, false))
    }

    @Test fun aLostConnectionIsNoEnd() {
        fun player(distant: Boolean) = Player(null).apply {
            this.distant = distant
            load("address", "", "", 300.0)
            eventProperty("duration", 1000.0)
            eventProperty("time-pos", 400.0)
            eventProperty("eof-reached", true)
        }
        assertTrue(player(false).ended)
        val lost = player(true)
        assertFalse(lost.ended)
        lost.keepConnected()
        assertTrue(lost.lost && lost.waiting && !lost.ended)
        lost.eventProperty("eof-reached", false)
        lost.eventProperty("time-pos", 403.0)
        assertFalse(lost.lost)
        lost.eventProperty("time-pos", 999.0)
        lost.eventProperty("eof-reached", true)
        assertTrue(lost.ended)
    }

    @Test fun readsAheadAsMemoryAllows() =
        assertEquals(listOf(64L, 128L, 256L), listOf(900L shl 20, 2048L shl 20, 8192L shl 20).map(::aheadFor))

    @Test fun levelsStayWithinReach() {
        assertEquals(0.75f, levelAfter(0.5f, 80f, 400, 1f), 0.001f)
        assertEquals(1f, levelAfter(0.5f, 900f, 400, 1f), 0f)
        assertEquals(2f, levelAfter(0.5f, 900f, 400, 2f), 0f)
        assertEquals(0f, levelAfter(0.5f, -900f, 400, 2f), 0f)
        assertEquals(100.0, mpvVolume(0.3f), 0.0)
        assertEquals(126.0, mpvVolume(2f), 0.1)
    }

    @Test fun tapsAddUp() {
        val taps = Taps()
        assertEquals(Taps.Is.First, taps.tap(Side.Left, 1000))
        assertEquals(Taps.Is.Again, taps.tap(Side.Left, 1200))
        assertEquals(Taps.Is.Again, taps.tap(Side.Left, 1800))
        assertEquals(Taps.Is.First, taps.tap(Side.Right, 2000))
        assertEquals(Taps.Is.First, taps.tap(Side.Right, 2500))
        assertEquals(Taps.Is.First, taps.tap(Side.Middle, 4000))
        assertEquals(Taps.Is.Middle, taps.tap(Side.Middle, 4200))
        assertEquals(Taps.Is.First, taps.tap(Side.Middle, 4400))
        val jumps = Jumps()
        assertEquals(listOf(-10, -20, 10, 20, 10), listOf(-10 to 0L, -10 to 500L, 10 to 900L, 10 to 1500L, 10 to 9000L).map { jumps.add(it.first, it.second) })
        val throttle = Throttle(300)
        assertEquals(listOf(true, false, true), listOf(0L, 200L, 400L).map(throttle::ready))
    }

    @Test fun zoomKeepsThePictureOnScreen() {
        val twice = Zoom().pinched(2f, 0f, 0f, 640, 360)
        assertEquals(1.0, twice.power, 0.001)
        assertEquals(0.25f, twice.pinched(1f, 9000f, 0f, 640, 360).x, 0.001f)
        assertEquals(0.1f, twice.pinched(1f, 128f, 0f, 640, 360).x, 0.001f)
        assertEquals(Zoom(), twice.pinched(0.51f, 0f, 0f, 640, 360).settled())
        assertEquals(6f, Zoom().pinched(20f, 0f, 0f, 640, 360).scale)
    }

    @Test fun speedsAndShapes() {
        assertEquals(listOf(0.25, 1.05, 4.0), listOf(0.1, 1.049, 9.0).map(::goodSpeed))
        assertEquals(listOf("1×", "1,25×", "0,5×"), listOf(1.0, 1.25, 0.5).map(::speedText))
        assertEquals(Aspect.entries, generateSequence(Aspect.Fit) { it.next() }.take(6).toList())
        assertEquals(Aspect.Fit, Aspect.Real.next())
        // Each sets everything that another may have changed.
        assertEquals(1, Aspect.entries.map { all -> all.settings().map { it.first } }.distinct().size)
        assertTrue("panscan" to "1" in Aspect.Fill.settings() && "keepaspect" to "no" in Aspect.Stretch.settings())
    }

    @Test fun keysOfRemotesAndKeyboards() {
        assertEquals(Act.Toggle, actOf(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, true, true, false))
        assertEquals(Act.Back, actOf(KeyEvent.KEYCODE_DPAD_LEFT, false, false, false))
        assertEquals(Act.Next, actOf(KeyEvent.KEYCODE_DPAD_RIGHT, false, false, true))
        assertNull(actOf(KeyEvent.KEYCODE_DPAD_LEFT, true, false, false))
        assertNull(actOf(KeyEvent.KEYCODE_SPACE, false, true, false))
        assertEquals(Act.Show, actOf(KeyEvent.KEYCODE_DPAD_CENTER, false, false, false))
    }

    @Test fun languagesHaveGreekNames() {
        for (code in listOf("el", "ell", "gre", "EL")) assertEquals("Ελληνικά", languageName(code))
        assertEquals("Αγγλικά", languageName("eng"))
        assertEquals("Γερμανικά", languageName("ger"))
        assertTrue(languageName("pt-BR").startsWith("Πορτογαλικά"))
        assertEquals("", languageName("und"))
        assertEquals("XQ", languageName("xq"))
        fun name(title: String, language: String) = Track("3", "sub", title, language, "", false, "").name
        assertEquals("Αγγλικά · SDH", name("SDH", "eng"))
        assertEquals("Ελληνικά (forced)", name("Ελληνικά (forced)", "gre"))
        assertEquals("Κομμάτι 3", name("", ""))
    }

    @Test fun waitsOnlyForSubtitlesOfThisDevice() {
        assertEquals(listOf("sub-add", "/a.srt", "select", "A", "el"), addingSubtitle("/a.srt", true, "A", "el").toList())
        assertEquals(listOf("async", "sub-add", "http://s/a.srt", "auto", "A", "el"), addingSubtitle("http://s/a.srt", false, "A", "el").toList())
    }

    @Test fun readsSubtitles() {
        val answer = readSubs(JSONObject("""{"title":"Dune 2021","found":[{"provider":"subdl","id":"a","name":"Dune.1080p","language":"el","exact":true},{"id":""}],"problems":["SubDL: λάθος κλειδί"]}"""))
        assertEquals(listOf(SubFound("subdl", "a", "Dune.1080p", "el", true)), answer.found)
        assertEquals(1, answer.problems.size)
        assertTrue(readSubs(JSONObject("{}")).found.isEmpty())
    }

    @Test fun asksErtForHls() {
        val ert = "https://a.example/bpk-tv/ERT1/default/index.mpd"
        assertEquals("https://a.example/bpk-tv/ERT1/default/index.m3u8", channelAddress(ert, false))
        assertEquals(ert, channelAddress(ert, true))
        for (other in listOf("https://a.example/live/index.mpd", "https://a.example/bpk-tv/x/index.m3u8")) assertEquals(other, channelAddress(other, false))
    }

    @Test fun readsChannels() {
        val answer = readChannels(JSONObject(CHANNELS))
        // Neither a file of the device nor the same channel twice.
        assertEquals(listOf("ert1", "ant1", "news", "old"), answer.channels.map { it.id })
        val news = answer.channels[2]
        assertEquals("Agent 1X-Evil: 1", news.agent)
        assertNull(news.logo)
        assertEquals("Άλλα", answer.channels[3].group)
        assertTrue(channelProblem(answer.channels[1]).contains("Ελλάδα"))
        val sections = channelSections(answer.channels, setOf("ant1"), listOf("news", "gone"), "", null)
        assertEquals(listOf("Αγαπημένα", "Είδες τελευταία", "Γενικά", "Ειδήσεις", "Άλλα"), sections.map { it.first })
        assertEquals(listOf("news"), channelSections(answer.channels, emptySet(), emptyList(), "ειδησεισ", null).single().second.map { it.id })
        assertEquals("old", channelBeside(answer.channels, answer.channels[0], -1)?.id)
        assertEquals("ert1", channelBeside(answer.channels, answer.channels[3], 1)?.id)
        assertNull(channelBeside(answer.channels.take(1), answer.channels[0], 1))
        assertFalse(Watch.Channel(news, answer.channels).hasPlace)
        assertEquals("example.com · tv.m3u", listName("https://me:secret@example.com/abc/tv.m3u?password=1"))
    }

    @Test fun rememberedForTheNextTime() {
        val context = RuntimeEnvironment.getApplication()
        val store = Store(context)
        val file = File(context.filesDir, "a.srt").apply { writeText("x") }
        store.noteSubtitle("/v/a.mkv", file.path, "el", "A")
        store.noteSubtitle("/v/a.mkv", file.path, "el", "B")
        assertEquals(listOf("B"), Store(context).subtitles("/v/a.mkv").map { it.getString("title") })
        file.delete()
        assertTrue(store.subtitles("/v/a.mkv").isEmpty() && store.subtitles("/v/b.mkv").isEmpty())
        for (id in listOf("a", "b", "a")) store.noteChannel(id)
        assertEquals(listOf("a", "b"), store.tvLast)
        store.aspect = Aspect.Wide
        store.setGesture(Gesture.Hold, false)
        assertEquals(Aspect.Wide, Store(context).aspect)
        assertFalse(Store(context).gesture(Gesture.Hold))
    }

    @Test fun putsFoldersInOrder() {
        fun item(title: String, year: Int?, played: Boolean) = Item(title, title, null, title, "", true, 0f, played, null, 0.0, false, false, year)
        val all = listOf(item("Ώρα 10", 2001, false), item("ωρα 2", null, true), item("Άλφα", 2020, false))
        assertEquals(listOf("Άλφα", "ωρα 2", "Ώρα 10"), arranged(all, Order.Name, false).map { it.title })
        assertEquals(listOf("Άλφα", "Ώρα 10"), arranged(all, Order.Newest, true).map { it.title })
        assertEquals(all, arranged(all, Order.Server, false))
    }

    @Test fun readsNoMoreThanAllowed() {
        assertEquals(1000, ByteArray(1000).inputStream().readLimited(1000)?.size)
        assertNull(ByteArray(1001).inputStream().readLimited(1000))
        assertNull(download("file:///etc/hosts"))
    }
}

const val CHANNELS = """{"channels":[
{"id":"ert1","name":"ΕΡΤ1","group":"Γενικά","logo":"http://127.0.0.1:1/ert.png","url":"https://a.example/1.m3u8","user_agent":null,"referrer":null,"quality":"1080p","geo_blocked":false,"part_time":false},
{"id":"ant1","name":"ANT1","group":"Γενικά","logo":null,"url":"https://a.example/2.m3u8","user_agent":null,"referrer":"https://ant1.example/","quality":"720p","geo_blocked":true,"part_time":false},
{"id":"ant1","name":"ANT1 ξανά","group":"Γενικά","logo":null,"url":"https://a.example/3.m3u8"},
{"id":"news","name":"Κανάλι 24 ωρών με πολύ μεγάλο όνομα","group":"Ειδήσεις","logo":"","url":"http://a.example/4.m3u8","user_agent":"Agent 1\r\nX-Evil: 1","referrer":"","quality":"","geo_blocked":false,"part_time":true},
{"id":"bad","name":"Αρχείο","group":"Γενικά","url":"file:///sdcard/a.mp4"},
{"id":"old","name":"Βουλή","group":"","logo":null,"url":"https://a.example/5.m3u8","quality":"576p","geo_blocked":false,"part_time":false}
],"problems":["Κύπρος: η λίστα δεν απάντησε"]}"""
