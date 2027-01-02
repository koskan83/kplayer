package app.kplayer

import android.app.Application
import android.graphics.Bitmap
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import dev.jdtech.mpv.MPVLib
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

class Pretend(override var watch: Watch?) : Stage {
    override val store = Store(RuntimeEnvironment.getApplication())
    override val player = Player(null)
    override val hud = Hud()
    override var title = "Μια σειρά με μεγάλο όνομα S01E02 · Το δεύτερο επεισόδιο"
    override var previous: Watch? = null
    override var following: Pair<Watch, Boolean>? = null
    override val translation = ""
    override val translating = false
    override var message by mutableStateOf<String?>(null)
    val asked = mutableListOf<String>()
    var reply = CompletableDeferred<JSONObject>()
    override val finding = SubSearch(CoroutineScope(Dispatchers.Unconfined), { "key" to "" }) { op, fields ->
        asked += "$op ${fields.toMap()}"
        reply.await()
    }
    override var brightness = 0.5f
    override var loudness = 0.5f
    override var sleep: Sleep? = null
    override val mayShrink = true
    var begun: Watch? = null
    var taken: SubFound? = null
    override fun begin(what: Watch) { begun = what }
    override fun leaveScreen() {}
    override fun fileLoaded() {}
    override fun translate() {}
    override fun cancelTranslation() {}
    override fun addSubtitle(uri: Uri) {}
    override fun takeSubtitle(sub: SubFound) { taken = sub }
    override fun subScale(by: Float) {}
    override fun turn(to: Turn) { store.turn = to }
    override fun usualBrightness() {}
    override fun shrink() {}
}

const val LANDSCAPE = "el-w640dp-h360dp-land-xhdpi"
const val PORTRAIT = "el-w360dp-h800dp-port-xhdpi"

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class, qualifiers = LANDSCAPE)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ScreenTest {
    @get:Rule val screen = createAndroidComposeRule<ComponentActivity>()

    private fun remote() = Pretend(Watch.Remote("1", "a")).apply {
        following = Watch.Remote("2", "b") to true
        player.eventProperty("duration", 3600.0)
        player.eventProperty("time-pos", 600.0)
        player.event(MPVLib.MpvEvent.MPV_EVENT_PLAYBACK_RESTART)
        player.tracks = listOf(
            Track("1", "sub", "", "gre", "subrip", true, ""), Track("2", "sub", "SDH", "eng", "subrip", false, ""), Track("1", "audio", "5.1", "eng", "aac", true, ""),
        )
        player.chapters = listOf(Chapter("Αρχή", 0.0), Chapter("Η συνέχεια", 500.0))
    }

    private fun show(stage: Stage) = screen.setContent { Look { PlayerView(stage) } }
    private val root get() = screen.onAllNodes(isRoot())[0]

    /** For looking at, when a folder has been given. */
    private fun picture(name: String) {
        val folder = File(System.getProperty("kplayer.pictures") ?: return).apply { mkdirs() }
        val view = screen.activity.window.decorView
        screen.runOnUiThread {
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            view.draw(android.graphics.Canvas(bitmap))
            File(folder, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 90, it) }
        }
    }

    private fun controlsFit() {
        val whole = root.fetchSemanticsNode().boundsInRoot
        for (says in listOf("Πίσω", "Περισσότερα", "Μικρό παράθυρο", "Προηγούμενο", "−10 δευτερόλεπτα", "Παύση", "+10 δευτερόλεπτα", "Επόμενο", "Υπότιτλοι", "Ήχος", "Ταχύτητα", "Εικόνα: Προσαρμογή", "Περιστροφή: Οριζόντια", "Κλείδωμα")) {
            val node = screen.onNodeWithContentDescription(says).assertIsDisplayed().fetchSemanticsNode()
            val box = node.boundsInRoot
            // Cut off nowhere.
            assertTrue("$says $box $whole", box.right <= whole.right && box.bottom <= whole.bottom && box.width >= node.size.width - 1 && box.height >= node.size.height - 1)
        }
    }

    @Test fun controlsFitSideways() { show(remote()); controlsFit(); picture("controls_landscape") }
    @Test @Config(qualifiers = PORTRAIT) fun controlsFitUpright() { show(remote()); controlsFit(); picture("controls_portrait") }

    private val long = "My.Long.Series.Name.S01E01.The.First.Episode.Of.The.Season.2160p.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265-GROUP"

    /** All of a long name is there, and the buttons still are too. */
    private fun longTitleFits(how: String) {
        val stage = remote()
        stage.title = long
        show(stage)
        controlsFit()
        val found = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()
        screen.onNodeWithText(long).performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult) { it(found) }
        assertTrue(found.single().lineCount > 1 && !found.single().hasVisualOverflow)
        picture("title_$how")
    }

    @Test fun longTitleFitsSideways() = longTitleFits("landscape")
    @Test @Config(qualifiers = PORTRAIT) fun longTitleFitsUpright() = longTitleFits("portrait")

    @Test @Config(qualifiers = PORTRAIT) fun cardsOfALineAreAlike() {
        val cards = listOf("Σύντομο" to "2020", "Μια ταινία με πολύ μεγάλο τίτλο που δεν χωράει σε μία γραμμή" to "2021", long to "")
        screen.setContent { Look {
            val room = roomFor(cards, 108.dp)
            androidx.compose.foundation.layout.Row(horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp)) {
                for ((n, card) in cards.withIndex()) Card(card.first, card.second, false, 0f, Modifier.width(108.dp).testTag("card$n"), {}, room) { Picture("none $n", it, "") { null } }
            }
        } }
        val heights = cards.indices.map { screen.onNodeWithTag("card$it").fetchSemanticsNode().size.height }
        assertEquals("$heights", 1, heights.distinct().size)
        picture("cards")
    }

    @Test fun panelsSideways() = panels("landscape")
    @Test @Config(qualifiers = PORTRAIT) fun panelsUpright() = panels("portrait")

    private fun panels(how: String) {
        val stage = remote()
        show(stage)
        for (panel in Panel.entries - Panel.Find) {
            screen.runOnIdle { stage.hud.panel = panel }
            screen.onAllNodesWithText(panel.title)[0].assertExists()
            picture("panel_${panel.name}_$how")
        }
        screen.runOnIdle { stage.hud.panel = null; stage.hud.help = true }
        screen.onNodeWithText("Χειρισμός με τα δάχτυλα").assertExists()
        picture("help_$how")
    }

    @Test fun fingersSeek() {
        val stage = remote()
        show(stage)
        root.performTouchInput {
            down(Offset(width * 0.3f, height * 0.5f))
            repeat(20) { moveBy(Offset(width * 0.02f, 0f), 50) }
        }
        screen.runOnIdle { assertTrue("${stage.hud.seek}", stage.hud.seek!!.second in 625.0..645.0) }
        picture("seek")
        root.performTouchInput { up() }
        screen.runOnIdle { assertTrue("${stage.player.position}", stage.player.position in 625.0..645.0) }
        // Let go at the top, nothing changes.
        val before = stage.player.position
        root.performTouchInput {
            down(Offset(width * 0.3f, height * 0.5f))
            repeat(10) { moveBy(Offset(width * 0.02f, 0f), 50) }
            moveTo(Offset(width * 0.5f, height * 0.05f))
            up()
        }
        screen.runOnIdle { assertEquals(before, stage.player.position, 0.001); assertNull(stage.hud.seek) }
        // From the edge it belongs to Android.
        root.performTouchInput {
            down(Offset(5f, height * 0.5f))
            repeat(10) { moveBy(Offset(width * 0.03f, 0f), 50) }
            up()
        }
        screen.runOnIdle { assertEquals(before, stage.player.position, 0.001) }
    }

    @Test fun fingersChangeLevels() {
        val stage = remote()
        show(stage)
        fun drag(x: Float, up: Float, name: String) {
            root.performTouchInput {
                down(Offset(width * x, height * 0.55f))
                repeat(10) { moveBy(Offset(0f, -height * up / 10), 30) }
            }
            screen.waitForIdle()
            picture(name)
            root.performTouchInput { up() }
            screen.waitForIdle()
        }
        drag(0.3f, 0.2f, "brightness")
        assertEquals(0.75f, stage.brightness, 0.01f)
        assertEquals(0.75f, stage.store.brightness, 0.01f)
        stage.loudness = 1.3f
        drag(0.7f, 0.2f, "volume")
        assertEquals(1.55f, stage.loudness, 0.01f)
        stage.store.setGesture(Gesture.Volume, false)
        drag(0.7f, 0.2f, "none")
        assertEquals(1.55f, stage.loudness, 0.01f)
    }

    @Test fun tapsJumpAndPause() {
        val stage = remote()
        stage.hud.controls = false
        show(stage)
        screen.mainClock.autoAdvance = false
        root.performTouchInput { repeat(3) { down(Offset(width * 0.9f, height * 0.5f)); advanceEventTime(30); up(); advanceEventTime(120) } }
        assertEquals(620.0, stage.player.position, 0.001)
        assertEquals(20, stage.hud.jump?.seconds)
        screen.mainClock.advanceTimeBy(150)
        picture("jump")
        screen.mainClock.advanceTimeBy(2000)
        assertFalse(stage.hud.controls)
        // One alone shows the buttons, after a moment.
        root.performTouchInput { down(Offset(width * 0.9f, height * 0.5f)); advanceEventTime(30); up() }
        assertFalse(stage.hud.controls)
        screen.mainClock.advanceTimeBy(400)
        assertTrue(stage.hud.controls)
    }

    @Test fun holdingIsFaster() {
        val stage = remote()
        show(stage)
        root.performTouchInput { down(Offset(width * 0.3f, height * 0.3f)) }
        screen.mainClock.advanceTimeBy(700)
        assertTrue(stage.hud.fast)
        picture("fast")
        root.performTouchInput { up() }
        screen.runOnIdle { assertFalse(stage.hud.fast) }
    }

    @Test fun twoFingersEnlarge() {
        val stage = remote()
        show(stage)
        root.performTouchInput {
            pinch(Offset(centerX - 50, height * 0.3f), Offset(centerX - 200, height * 0.3f), Offset(centerX + 50, height * 0.3f), Offset(centerX + 200, height * 0.3f))
        }
        screen.runOnIdle { assertTrue("${stage.hud.zoom}", stage.hud.zoom.scale in 2.5f..4.1f); assertNull(stage.hud.seek) }
        screen.runOnIdle { stage.hud.controls = true }
        screen.onNodeWithText("Χωρίς ζουμ").performClick()
        screen.runOnIdle { assertFalse(stage.hud.zoom.on) }
    }

    @Test fun lockedMeansLocked() {
        val stage = remote()
        show(stage)
        screen.onNodeWithContentDescription("Κλείδωμα").performClick()
        screen.onNodeWithContentDescription("Παύση").assertDoesNotExist()
        root.performTouchInput { swipe(Offset(width * 0.3f, height * 0.5f), Offset(width * 0.7f, height * 0.5f), 300) }
        screen.runOnIdle { assertEquals(600.0, stage.player.position, 0.0) }
        screen.mainClock.autoAdvance = false
        screen.runOnIdle { screen.activity.onBackPressedDispatcher.onBackPressed() }
        screen.waitForIdle()
        screen.mainClock.advanceTimeBy(200)
        assertTrue(stage.hud.locked && stage.hud.unlock && stage.hud.note!!.first.contains("κλειδωμένη"))
        picture("locked")
        screen.onNodeWithContentDescription("Ξεκλείδωμα").performClick()
        screen.waitForIdle()
        screen.mainClock.advanceTimeBy(200)
        assertFalse(stage.hud.locked)
        screen.onNodeWithContentDescription("Παύση").assertExists()
    }

    @Test fun channelsHaveNoTime() {
        val all = readChannels(JSONObject(CHANNELS)).channels
        val stage = Pretend(Watch.Channel(all[1], all)).apply {
            title = all[1].name
            previous = Watch.Channel(all[0], all)
            following = Watch.Channel(all[2], all) to false
            player.eventProperty("duration", 60.0)
        }
        // Still loading, so the buttons stay out of the way of the clock.
        stage.message = channelProblem(all[1])
        show(stage)
        screen.onNodeWithText("ΖΩΝΤΑΝΑ").assertIsDisplayed()
        screen.onNodeWithContentDescription("Θέση στο βίντεο").assertDoesNotExist()
        screen.onNodeWithContentDescription("+10 δευτερόλεπτα").assertDoesNotExist()
        picture("channel")
        root.performTouchInput { swipe(Offset(width * 0.85f, height * 0.65f), Offset(width * 0.4f, height * 0.65f), 300) }
        screen.runOnIdle { assertEquals(stage.following!!.first, stage.begun); assertEquals(0.0, stage.player.position, 0.0) }
        screen.onNodeWithText("Ξανά").performClick()
        screen.runOnIdle { assertEquals(stage.watch, stage.begun) }
    }

    @Test fun findsSubtitles() {
        val stage = remote()
        stage.finding.about("Show.S01E02.mkv", "7")
        stage.hud.panel = Panel.Find
        show(stage)
        screen.onNodeWithText("Ψάχνει…").assertExists()
        assertTrue(stage.asked[0], "typed=false" in stage.asked[0] && "name=Show.S01E02.mkv" in stage.asked[0] && "id=7" in stage.asked[0])
        stage.reply.complete(JSONObject("""{"title":"Show S01E02","found":[{"provider":"OpenSubtitles","id":"a","name":"Show.S01E02.1080p.WEB.H264","language":"el","exact":true},{"provider":"SubDL","id":"b","name":"Show S01 complete","language":"eng"}],"problems":["SubDL: δεν απάντησε"]}"""))
        screen.waitUntil(5000) { stage.finding.answer != null }
        screen.onNodeWithText("ίδια έκδοση").assertExists()
        screen.onNodeWithText("Αγγλικά · SubDL").assertExists()
        picture("find")
        screen.onNodeWithText("Show.S01E02.1080p.WEB.H264").performClick()
        screen.runOnIdle { assertEquals("a", stage.taken?.id) }
        screen.onNode(hasSetTextAction()).performTextReplacement("Άλλο")
        screen.onNodeWithContentDescription("Αναζήτηση").performClick()
        screen.runOnIdle { assertTrue(stage.asked[1], "typed=true" in stage.asked[1] && "name=Άλλο" in stage.asked[1]) }
    }

    @Test fun tellsWhenSubtitlesCannotBeSearched() {
        val stage = remote()
        stage.finding.about("a.mkv", null)
        stage.hud.panel = Panel.Find
        stage.reply.completeExceptionally(Problem("Δεν υπάρχει σύνδεση."))
        show(stage)
        screen.waitUntil(5000) { stage.finding.problem != null }
        screen.onNodeWithText("Δεν υπάρχει σύνδεση.").assertExists()
        screen.onNodeWithText("Ψάχνει…").assertDoesNotExist()
    }

    @Test @Config(qualifiers = PORTRAIT) fun televisionUpright() = television("portrait")
    @Test fun televisionSideways() = television("landscape")

    private fun television(how: String) {
        val store = Store(RuntimeEnvironment.getApplication())
        val asked = mutableListOf<Any?>()
        var works = false
        val tv = Tv(store) { _, fields ->
            asked += fields.toMap()["refresh"]
            if (works) JSONObject(CHANNELS) else throw Problem("Δεν υπάρχει σύνδεση.")
        }
        var played: Watch.Channel? = null
        screen.setContent { Look { TvView(tv) { played = it } } }
        screen.onNodeWithText("Δεν υπάρχει σύνδεση.").assertExists()
        works = true
        screen.onNodeWithText("Ξανά").performClick()
        screen.onNodeWithText("Κύπρος: η λίστα δεν απάντησε").assertExists()
        assertEquals(listOf<Any?>(false, true), asked)
        screen.onAllNodesWithContentDescription("Στα αγαπημένα")[1].performClick()
        screen.onNodeWithText("Αγαπημένα").assertExists()
        assertEquals(setOf("ant1"), store.tvFavourites)
        screen.onAllNodesWithText("Μόνο στην Ελλάδα")[0].assertExists()
        picture("tv_$how")
        screen.onNode(hasSetTextAction()).performTextReplacement("βουλη")
        // The name stands also where the logo would be.
        screen.onAllNodesWithText("Βουλή")[0].performClick()
        screen.runOnIdle { assertEquals("old", played?.channel?.id) }
    }

    @Test @Config(qualifiers = PORTRAIT) fun gesturesCanBeSwitchedOff() {
        val store = Store(RuntimeEnvironment.getApplication())
        screen.setContent { Look { GesturesBox(store) } }
        screen.onNodeWithText(Gesture.Seek.title).performClick()
        screen.onNodeWithText("20").performClick()
        screen.runOnIdle { assertFalse(store.gesture(Gesture.Seek)); assertTrue(store.gesture(Gesture.Zoom)); assertEquals(20, store.jumpSeconds) }
        picture("settings")
    }

    @Test @Config(qualifiers = PORTRAIT) fun knowsWhatItRunsOn() {
        val app = RuntimeEnvironment.getApplication()
        assertEquals(Gadget.Phone, Gadget.of(app))
        RuntimeEnvironment.setQualifiers("+sw800dp-w800dp-h1280dp")
        assertEquals(Gadget.Tablet, Gadget.of(app))
        val features = org.robolectric.Shadows.shadowOf(app.packageManager)
        features.setSystemFeature("org.chromium.arc", true)
        assertEquals(Gadget.Computer, Gadget.of(app))
        features.setSystemFeature("android.software.leanback", true)
        assertEquals(Gadget.Tv, Gadget.of(app))
    }

    @Test @Config(qualifiers = PORTRAIT) fun tabsCanBeSwitchedOff() {
        val store = Store(RuntimeEnvironment.getApplication())
        var off by mutableStateOf(store.switchedOff)
        screen.setContent { Look { ShownBox(off) { off = toggled(off, it); store.switchedOff = off } } }
        screen.onNodeWithText("Prime Video").assertIsOn().performClick().assertIsOff()
        screen.onNodeWithText("Επόμενα επεισόδια").performClick()
        screen.runOnIdle { assertEquals(setOf("site_Prime", "Next"), store.switchedOff) }
        picture("shown")
        screen.onNodeWithText("Prime Video").performClick().assertIsOn()
    }
}
