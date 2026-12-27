package app.kplayer

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import kotlin.math.abs
import kotlin.math.cbrt
import kotlin.math.hypot
import kotlin.math.ln

/** What fingers may do on the video. Each can be switched off in the settings. */
enum class Gesture(val title: String) {
    Seek("Οριζόντιο σύρσιμο: μετακίνηση στο βίντεο"),
    Brightness("Κάθετα αριστερά: φωτεινότητα"),
    Volume("Κάθετα δεξιά: ένταση"),
    DoubleTap("Διπλό άγγιγμα: πίσω, παύση, μπροστά"),
    Hold("Παρατεταμένο πάτημα: ταχύτητα 2×"),
    Zoom("Τσίμπημα: ζουμ, με δύο δάχτυλα μετακίνηση"),
}

enum class Way { Sideways, Upright }
enum class Side { Left, Middle, Right }

/** The direction of a drag, once it is long enough to have one. */
fun wayOf(x: Float, y: Float, slop: Float): Way? = when {
    hypot(x, y) < slop -> null
    abs(x) > abs(y) -> Way.Sideways
    else -> Way.Upright
}

/** Whether a drag that begins here belongs to Android: back, home, or the bars. */
fun nearEdge(x: Float, y: Float, width: Int, height: Int, margin: Float) =
    x < margin || y < margin || x > width - margin || y > height - margin

fun sideOf(x: Float, width: Int) = if (x < width * 0.35f) Side.Left else if (x > width * 0.65f) Side.Right else Side.Middle

const val SWIPE_SECONDS = 90.0
/** Dropping a drag up here takes it back. */
const val CANCEL_ZONE = 0.14f

/** A drag along the video. Slowly, the whole width is a minute and a half; a quick finger goes up to four times as far. */
class SeekDrag(val from: Double, private val duration: Double) {
    var target = from
        private set
    private var pace = 0.0

    /** `share`: how much of the width the finger has moved, in so many milliseconds. */
    fun move(share: Double, millis: Long): Double {
        pace = pace * 0.7 + abs(share) / (millis.coerceAtLeast(1) / 1000.0) * 0.3
        val gain = 1 + ((pace - 0.8) * 1.5).coerceIn(0.0, 3.0)
        target = (target + share * SWIPE_SECONDS * gain).coerceIn(0.0, duration)
        return target
    }
}

/** "+0:35  [12:34]" */
fun seekText(from: Double, to: Double) = "${if (to < from) "−" else "+"}${clock(abs(to - from))}  [${clock(to)}]"

/** A level after a drag: the height of the screen is a bit more than from nothing to everything. */
fun levelAfter(start: Float, up: Float, height: Int, most: Float) = (start + up / (height * 0.8f)).coerceIn(0f, most)

/** mpv counts loudness by the cube: twice as strong is 126, not 200. */
fun mpvVolume(loudness: Float) = if (loudness <= 1) 100.0 else 100 * cbrt(loudness.toDouble())

/** Lets something through only once in a while. */
class Throttle(private val millis: Long) {
    private var last: Long? = null
    fun ready(now: Long): Boolean {
        if (last?.let { now - it < millis } == true) return false
        last = now
        return true
    }
}

/** How many seconds quick jumps in the same direction make together. */
class Jumps {
    private var last = 0L
    var total = 0
        private set

    fun add(seconds: Int, now: Long): Int {
        total = if (total != 0 && now - last < TOGETHER && total > 0 == seconds > 0) total + seconds else seconds
        last = now
        return total
    }

    companion object { const val TOGETHER = 900L }
}

/** Tells a second tap from a first. After a double tap at a side, each tap there counts. */
class Taps {
    enum class Is { First, Again, Middle }
    private var last = Long.MIN_VALUE / 2
    private var side: Side? = null
    private var jumping = false

    fun tap(at: Side, now: Long): Is {
        val same = at == side && now - last <= if (jumping) Jumps.TOGETHER else DOUBLE
        side = at.takeUnless { same && at == Side.Middle }
        last = now
        jumping = same && at != Side.Middle
        return if (!same) Is.First else if (at == Side.Middle) Is.Middle else Is.Again
    }

    companion object { const val DOUBLE = 300L }
}

/** How much the picture is enlarged, and which part is seen. The part counts in sizes of the enlarged picture. */
data class Zoom(val scale: Float = 1f, val x: Float = 0f, val y: Float = 0f) {
    val on get() = scale > 1f
    /** What mpv calls video-zoom. */
    val power get() = ln(scale.toDouble()) / ln(2.0)

    fun pinched(by: Float, panX: Float, panY: Float, width: Int, height: Int): Zoom {
        val to = (scale * by).coerceIn(1f, 6f)
        val room = (1 - 1 / to) / 2
        return Zoom(to, (x + panX / (width * to)).coerceIn(-room, room), (y + panY / (height * to)).coerceIn(-room, room))
    }

    /** Almost not enlarged is not enlarged. */
    fun settled() = if (scale < 1.05f) Zoom() else this
}

/** What the fingers on the video lead to. */
interface Fingers {
    fun tap(at: Offset, size: IntSize, time: Long)
    /** `by`: since the call before, so many milliseconds ago. */
    fun drag(way: Way, start: Offset, at: Offset, by: Offset, size: IntSize, millis: Long)
    fun dropped(kept: Boolean)
    fun hold(on: Boolean)
    fun pinch(by: Float, pan: Offset, size: IntSize)
    fun pinched()
}

/** One gesture at a time: what it has begun as, it stays until every finger is up. */
fun Modifier.fingers(key: Any?, edge: Dp, to: Fingers) = pointerInput(key, to) {
    awaitEachGesture {
        val down = awaitFirstDown()
        val margin = edge.toPx()
        val atEdge = nearEdge(down.position.x, down.position.y, size.width, size.height, margin)
        var way: Way? = null
        var held = false
        var two = false
        // Neither a tap any more nor anything of ours.
        var dead = false
        var time = down.uptimeMillis
        var kept = false
        try {
            while (true) {
                val undecided = way == null && !held && !two && !dead
                val left = viewConfiguration.longPressTimeoutMillis - (time - down.uptimeMillis)
                val event = if (undecided) withTimeoutOrNull(left.coerceAtLeast(1)) { awaitPointerEvent() } else awaitPointerEvent()
                if (event == null) {
                    held = true
                    to.hold(true)
                    continue
                }
                val millis = event.changes.first().uptimeMillis - time
                time += millis
                val finger = event.changes.find { it.id == down.id }
                if (event.changes.none { it.pressed }) {
                    kept = true
                    if (undecided) to.tap(down.position, size, time)
                    break
                }
                if (way == null && !held && !dead && event.changes.count { it.pressed } > 1) two = true
                if (two) {
                    if (event.changes.count { it.pressed } > 1) to.pinch(event.calculateZoom(), event.calculatePan(), size)
                } else if (!held && !dead && finger != null) {
                    if (way == null) {
                        val moved = finger.position - down.position
                        way = wayOf(moved.x, moved.y, viewConfiguration.touchSlop)
                        if (way != null && atEdge) {
                            way = null
                            dead = true
                        }
                    }
                    way?.let { to.drag(it, down.position, finger.position, finger.positionChange(), size, millis) }
                }
                event.changes.forEach { it.consume() }
            }
        } finally {
            // Also when the gesture is taken away in the middle.
            if (held) to.hold(false)
            if (way != null) to.dropped(kept)
            if (two) to.pinched()
        }
    }
}
