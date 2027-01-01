package app.kplayer

import kotlin.math.abs

/** Nearer to the end than this, in seconds, nothing is missing. */
private const val NEAR = 10.0
/** From here on a video counts as seen; its length may be written wrong by a little. */
private const val ALMOST = 0.95
/** Playing on for this long means that the connection is back. */
private const val MOVED = 2.0
/** What is waited after each attempt, in milliseconds. */
private val waits = longArrayOf(1000, 2000, 4000, 8000, 15000, 15000, 15000, 15000)
private const val TRIES_AT_THE_END = 2

/** For mpv a lost connection looks like the end of the file. This tells them apart.
 *  The same rules are in `rescue.rs` of kplayer-mpv, for Windows. */
class Rescue {
    enum class Is { Ended, Lost, Again, GaveUp }

    /** The last place that was seen, in seconds. */
    var last = 0.0
        private set
    /** Attempts so far; null while all is well. */
    private var tries: Int? = null
    private var next = 0L

    @Synchronized
    fun begin(at: Double) {
        last = at
        tries = null
    }

    /** Notes a place on the way, and says whether it is one: mpv may jump to the very end to have some picture. */
    @Synchronized
    fun at(place: Double, duration: Double, seeking: Boolean): Boolean {
        if (tries == null) last = place
        else if (abs(place - last) > MOVED && !nearEnd(place, duration)) {
            last = place
            // The user may have chosen another place, which is not there yet either.
            tries = if (seeking) 0 else null
            next = 0
        } else return false
        return true
    }

    fun early(duration: Double) = !nearEnd(last, duration)

    /** At an end: what it is. With `Again` it is to be tried now. */
    @Synchronized
    fun end(duration: Double, now: Long): Is {
        if (!early(duration)) return Is.Ended
        val almost = last >= duration * ALMOST
        val so = tries ?: 0
        if (tries != null && now < next) return Is.Lost
        if (so >= if (almost) TRIES_AT_THE_END else waits.size) return if (almost) Is.Ended else Is.GaveUp
        tries = so + 1
        next = now + waits[so]
        return Is.Again
    }

    /** The user wants it tried once more. */
    @Synchronized
    fun afresh() {
        tries = 0
        next = 0
    }

    // Without a length nothing can be told.
    private fun nearEnd(place: Double, duration: Double) = duration <= 0 || duration - place <= minOf(NEAR, duration * (1 - ALMOST))
}

/** How much of a video is read ahead, in megabytes, on a device with this much memory. */
fun aheadFor(memory: Long) = (memory / 16 shr 20).coerceIn(64, 256)
