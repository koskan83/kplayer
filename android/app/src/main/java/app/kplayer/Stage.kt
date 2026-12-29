package app.kplayer

import android.content.pm.ActivityInfo
import android.net.Uri
import android.os.SystemClock
import android.view.KeyEvent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.IntSize
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/** How the picture fills the screen, in the words of mpv. */
enum class Aspect(val title: String, private val fill: Boolean = false, private val stretch: Boolean = false, private val ratio: String = "-1", private val real: Boolean = false) {
    Fit("Προσαρμογή"), Fill("Γέμισμα", fill = true), Stretch("Τέντωμα", stretch = true), Wide("16:9", ratio = "16:9"), Old("4:3", ratio = "4:3"), Real("100%", real = true);

    fun next() = entries[(ordinal + 1) % entries.size]
    fun settings() = listOf(
        "panscan" to if (fill) "1" else "0", "keepaspect" to if (stretch) "no" else "yes",
        "video-aspect-override" to ratio, "video-unscaled" to if (real) "yes" else "no",
    )
}

/** Which way the screen is held while playing. */
enum class Turn(val title: String, val wanted: Int) {
    Sideways("Οριζόντια", ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE),
    Upright("Κάθετα", ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT),
    Auto("Αυτόματα", ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR);

    fun next() = entries[(ordinal + 1) % entries.size]
}

/** `at`: when playing stops, on the clock of the device; none for the end of the video. */
data class Sleep(val at: Long?)

const val SPEED_LEAST = 0.25
const val SPEED_MOST = 4.0
/** In steps of 0.05. */
fun goodSpeed(speed: Double) = (Math.round(speed * 20) / 20.0).coerceIn(SPEED_LEAST, SPEED_MOST)
fun speedText(speed: Double) = "%.2f".format(java.util.Locale.ROOT, speed).trimEnd('0').trimEnd('.').replace('.', ',') + "×"

enum class Panel(val title: String, val from: Panel? = null) {
    Subtitles("Υπότιτλοι"), Find("Υπότιτλοι στο internet", Subtitles), Audio("Ήχος"), Speed("Ταχύτητα"), More("Περισσότερα"),
    Chapters("Κεφάλαια", More), Sleep("Χρονοδιακόπτης ύπνου", More),
}

data class Level(val volume: Boolean, val value: Float)
data class Jump(val seconds: Int, val nth: Int)

/** What lies over the picture. */
class Hud {
    var controls by mutableStateOf(true)
    var panel by mutableStateOf<Panel?>(null)
    var locked by mutableStateOf(false)
    var unlock by mutableStateOf(false)
    var help by mutableStateOf(false)
    /** In a small window over other apps there is room only for the picture. */
    var small by mutableStateOf(false)
    /** The last press came from keys, so something has to have the focus. */
    var byKeys by mutableStateOf(byRemote)
    /** Goes up with every press, so that the controls stay a little longer. */
    var pressed by mutableIntStateOf(0)
    /** Where the video was, and where the finger would take it. */
    var seek by mutableStateOf<Pair<Double, Double>?>(null)
    var cancelling by mutableStateOf(false)
    var level by mutableStateOf<Level?>(null)
    var jump by mutableStateOf<Jump?>(null)
    var fast by mutableStateOf(false)
    var zoom by mutableStateOf(Zoom())
    /** A few words that go away by themselves. The number tells the same words apart. */
    var note by mutableStateOf<Pair<String, Int>?>(null)
    /** The part that is repeated; without an end while the user is still choosing it. */
    var loop by mutableStateOf<Pair<Double, Double?>?>(null)
    private val jumps = Jumps()

    fun say(text: String) { note = text to (note?.second ?: 0) + 1 }
    fun jumped(seconds: Int) { jump = Jump(jumps.add(seconds, SystemClock.uptimeMillis()), (jump?.nth ?: 0) + 1) }
}

/** What the player's screen shows and can do. The activity is one; tests have their own. */
interface Stage {
    val store: Store
    val player: Player?
    val hud: Hud
    val watch: Watch?
    val title: String
    val previous: Watch?
    /** What comes after this, and whether it may begin by itself. */
    val following: Pair<Watch, Boolean>?
    val translation: String
    val translating: Boolean
    var message: String?
    val finding: SubSearch
    /** From 0 to 1, of this window only. */
    var brightness: Float
    /** From 0 to 1 it is the device's own; up to 2 the player makes it louder. */
    var loudness: Float
    var sleep: Sleep?
    val mayShrink: Boolean

    fun begin(what: Watch)
    fun leaveScreen()
    fun fileLoaded()
    fun translate()
    fun cancelTranslation()
    fun addSubtitle(uri: Uri)
    fun takeSubtitle(sub: SubFound)
    fun subScale(by: Float)
    fun turn(to: Turn)
    fun usualBrightness()
    fun shrink()
}

val Stage.live get() = watch is Watch.Channel

fun Stage.toggle() {
    val (player, now) = (player ?: return) to watch
    when {
        // Something live has no beginning to go back to.
        now is Watch.Channel && (player.ended || !player.playing && !player.waiting) -> begin(now)
        player.ended -> { player.seek(0.0); player.pause(false) }
        else -> player.pause(!player.paused)
    }
}

fun Stage.jump(seconds: Int) {
    val player = player ?: return
    if (live || player.duration <= 0) return
    player.step(seconds.toDouble())
    hud.jumped(seconds)
}

fun Stage.go(forward: Boolean) {
    val to = if (forward) following?.first else previous
    if (to != null) begin(to)
}

fun Stage.speed(to: Double) {
    store.speed = goodSpeed(to)
    player?.set("speed", "${store.speed}")
}

fun Stage.aspect(to: Aspect) {
    store.aspect = to
    for ((name, value) in to.settings()) player?.set(name, value)
}

fun Stage.zoom(to: Zoom) {
    hud.zoom = to
    player?.set("video-zoom", "${to.power}")
    player?.set("video-pan-x", "${to.x}")
    player?.set("video-pan-y", "${to.y}")
}

/** First press: from here. Second: until here. Third: no more. */
fun Stage.loop() {
    val player = player ?: return
    val now = hud.loop
    val at = player.position
    hud.loop = when {
        now == null -> { hud.say("Επανάληψη από ${clock(at)}. Πάτησε ξανά στο τέλος της."); at to null }
        now.second != null -> { hud.say("Τέλος η επανάληψη"); null }
        at < now.first + 1 -> { hud.say("Το τέλος πρέπει να είναι μετά το ${clock(now.first)}"); now }
        else -> { hud.say("Επανάληψη ${clock(now.first)} – ${clock(at)}"); now.first to at }
    }
    player.set("ab-loop-a", hud.loop?.first?.toString() ?: "no")
    player.set("ab-loop-b", hud.loop?.second?.toString() ?: "no")
}

fun Stage.lock(on: Boolean) {
    hud.locked = on
    hud.unlock = on
    hud.controls = !on
    hud.panel = null
}

/** Turns what the fingers do into what the video does. */
class VideoFingers(private val stage: Stage, private val scope: CoroutineScope) : Fingers {
    private val hud get() = stage.hud
    private val taps = Taps()
    private var single: Job? = null
    private var seek: SeekDrag? = null
    private var throttle = Throttle(PEEK_EVERY)
    private var start = 0f
    /** Of a drag that changes the channel. */
    private var aside = 0f

    private fun on(gesture: Gesture) = stage.store.gesture(gesture)

    private fun tapped() {
        hud.byKeys = false
        if (hud.panel != null) hud.panel = null else hud.controls = !hud.controls
    }

    override fun tap(at: Offset, size: IntSize, time: Long) {
        if (!on(Gesture.DoubleTap)) return tapped()
        val side = sideOf(at.x, size.width)
        val kind = taps.tap(side, time)
        // The first of two taps must not do anything yet.
        single?.cancel()
        when (kind) {
            Taps.Is.First -> single = scope.launch {
                delay(Taps.DOUBLE)
                tapped()
            }
            Taps.Is.Middle -> stage.toggle()
            Taps.Is.Again -> stage.jump(if (side == Side.Left) -stage.store.jumpSeconds else stage.store.jumpSeconds)
        }
    }

    override fun drag(way: Way, start: Offset, at: Offset, by: Offset, size: IntSize, millis: Long) {
        val player = stage.player ?: return
        if (way == Way.Sideways) {
            if (!on(Gesture.Seek)) return
            if (stage.live) {
                aside = (at.x - start.x) / size.width
                return
            }
            if (player.duration <= 0) return
            val drag = seek ?: SeekDrag(player.position, player.duration).also { seek = it; throttle = Throttle(PEEK_EVERY) }
            val to = drag.move(by.x / size.width.toDouble(), millis)
            hud.seek = drag.from to to
            // Only for a finger that has gone up there on purpose.
            hud.cancelling = at.y < size.height * CANCEL_ZONE && start.y > size.height * CANCEL_ZONE * 1.5f
            if (!hud.cancelling && !player.waiting && throttle.ready(SystemClock.uptimeMillis())) player.peek(to)
            return
        }
        val volume = start.x > size.width / 2
        if (!on(if (volume) Gesture.Volume else Gesture.Brightness)) return
        if (hud.level == null) this.start = if (volume) stage.loudness else stage.brightness
        val value = levelAfter(this.start, start.y - at.y, size.height, if (volume) 2f else 1f)
        if (volume) stage.loudness = value else stage.brightness = value
        hud.level = Level(volume, value)
    }

    override fun dropped(kept: Boolean) {
        seek?.let { stage.player?.seek(if (kept && !hud.cancelling) it.target else it.from) }
        if (hud.level?.volume == false) stage.store.brightness = stage.brightness
        if (kept && aside > 0.2f) stage.go(false) else if (kept && aside < -0.2f) stage.go(true)
        seek = null
        aside = 0f
        hud.seek = null
        hud.cancelling = false
        hud.level = null
    }

    override fun hold(on: Boolean) {
        val player = stage.player ?: return
        if (on && (!on(Gesture.Hold) || stage.live || player.paused)) return
        if (!on && !hud.fast) return
        hud.fast = on
        player.set("speed", if (on) "${maxOf(2.0, stage.store.speed)}" else "${stage.store.speed}")
    }

    override fun pinch(by: Float, pan: Offset, size: IntSize) {
        if (on(Gesture.Zoom)) stage.zoom(hud.zoom.pinched(by, pan.x, pan.y, size.width, size.height))
    }

    override fun pinched() {
        if (!on(Gesture.Zoom)) return
        stage.zoom(hud.zoom.settled())
        hud.say("Ζουμ ${(hud.zoom.scale * 100).roundToInt()}%")
    }

    private companion object { const val PEEK_EVERY = 300L }
}

/** What a key asks for. */
enum class Act { Toggle, Play, Pause, Back, Forward, Next, Previous, Show }

/** Arrows are for moving among the buttons while there are any; keys made for players always work. */
fun actOf(key: Int, controls: Boolean, panel: Boolean, live: Boolean): Act? = when (key) {
    KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, KeyEvent.KEYCODE_HEADSETHOOK -> Act.Toggle
    KeyEvent.KEYCODE_MEDIA_PLAY -> Act.Play
    KeyEvent.KEYCODE_MEDIA_PAUSE, KeyEvent.KEYCODE_MEDIA_STOP -> Act.Pause
    KeyEvent.KEYCODE_MEDIA_NEXT, KeyEvent.KEYCODE_CHANNEL_UP -> Act.Next
    KeyEvent.KEYCODE_MEDIA_PREVIOUS, KeyEvent.KEYCODE_CHANNEL_DOWN -> Act.Previous
    KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> Act.Forward
    KeyEvent.KEYCODE_MEDIA_REWIND -> Act.Back
    else -> if (panel || controls) null else when (key) {
        KeyEvent.KEYCODE_SPACE -> Act.Toggle
        KeyEvent.KEYCODE_DPAD_LEFT -> if (live) Act.Previous else Act.Back
        KeyEvent.KEYCODE_DPAD_RIGHT -> if (live) Act.Next else Act.Forward
        KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> Act.Show
        else -> null
    }
}

fun Stage.act(what: Act) {
    val player = player
    when (what) {
        Act.Toggle -> toggle()
        Act.Play -> player?.pause(false)
        Act.Pause -> player?.pause(true)
        Act.Back -> jump(-store.jumpSeconds)
        Act.Forward -> jump(store.jumpSeconds)
        Act.Next -> go(true)
        Act.Previous -> go(false)
        Act.Show -> { hud.byKeys = true; hud.controls = true }
    }
}
