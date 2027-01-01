package app.kplayer

import android.app.ActivityManager
import android.content.Context
import android.os.SystemClock
import android.util.Log
import android.view.SurfaceHolder
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.jdtech.mpv.MPVLib
import dev.jdtech.mpv.MPVLib.MpvEndFileReason
import dev.jdtech.mpv.MPVLib.MpvEvent
import dev.jdtech.mpv.MPVLib.MpvFormat
import java.io.File

/** A track as mpv describes it. `file` is empty when it is inside the video. */
data class Track(
    val id: String, val type: String, val title: String, val language: String, val codec: String, val selected: Boolean, val file: String,
) {
    val name: String get() {
        val spoken = languageName(language)
        // Many titles are only the language once more.
        val known = title.isNotEmpty() && (spoken.isEmpty() || plain(spoken) in plain(title))
        return (if (known) title else listOf(spoken, title).filter { it.isNotEmpty() }.joinToString(" · ")).ifEmpty { "Κομμάτι $id" }
    }
}

data class Chapter(val title: String, val at: Double)

/** Subtitles that are pictures have no text to translate. */
private val pictureCodecs = setOf("hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "dvb_teletext", "xsub", "arib_caption")

fun isGreek(language: String) = language.lowercase() in setOf("el", "ell", "gre", "gr") || language.startsWith("el-")
private fun isEnglish(language: String) = language.lowercase() in setOf("en", "eng") || language.startsWith("en-")

fun addingSubtitle(file: String, select: Boolean, title: String, language: String): Array<String> {
    val add = arrayOf("sub-add", file, if (select) "select" else "auto", title, language)
    return if ("://" in file) arrayOf("async", *add) else add
}

/** Which subtitle to translate: the one on screen, else English, else any other text. */
fun chooseToTranslate(subs: List<Track>): Result<Int> {
    fun usable(t: Track) = t.codec !in pictureCodecs && !isGreek(t.language)
    val best = subs.indices.filter { usable(subs[it]) }.maxWithOrNull(compareBy({ subs[it].selected }, { isEnglish(subs[it].language) }, { -it }))
    return when {
        best != null -> Result.success(best)
        subs.isEmpty() -> Result.failure(Problem("Το βίντεο δεν έχει υπότιτλους για μετάφραση."))
        else -> Result.failure(Problem("Δεν υπάρχουν υπότιτλοι σε μορφή κειμένου για μετάφραση."))
    }
}

private fun createMpv(context: Context, certificates: File?, subScale: Float): MPVLib {
    val home = File(context.filesDir, "mpv").apply { mkdirs() }
    // Subtitles without a font of their own need one with Greek letters.
    val font = File(home, "subfont.ttf")
    val system = listOf("Roboto-Regular.ttf" to "Roboto", "NotoSans-Regular.ttf" to "Noto Sans", "DroidSans.ttf" to "Droid Sans")
        .map { (file, family) -> File("/system/fonts", file) to family }.firstOrNull { it.first.canRead() }
    if (!font.exists()) system?.first?.copyTo(font)
    // Asked for by name: otherwise mpv takes any font of the system, also a narrow one or one without Greek.
    val family = system?.second ?: "sans-serif"
    val memory = ActivityManager.MemoryInfo().also(context.getSystemService(ActivityManager::class.java)::getMemoryInfo).totalMem
    val mpv = MPVLib.create(context) ?: throw Problem("Ο player δεν ξεκίνησε.")
    val options = listOf(
        "config" to "no", "config-dir" to home.path, "sub-fonts-dir" to home.path, "osd-fonts-dir" to home.path,
        "sub-font" to family, "osd-font" to family,
        "vo" to "gpu", "gpu-context" to "android", "opengl-es" to "yes",
        "hwdec" to "mediacodec,mediacodec-copy", "ao" to "audiotrack,opensles",
        "force-window" to "no", "idle" to "yes", "keep-open" to "yes", "volume-max" to "130", "osd-level" to "0", "input-default-bindings" to "no",
        "reset-on-next-file" to "sub-delay,audio-delay",
        "slang" to "el,ell,gre,gr,en,eng", "sub-codepage" to "cp1253", "sub-scale" to "$subScale",
        "demuxer-max-bytes" to "${aheadFor(memory)}MiB", "demuxer-max-back-bytes" to "32MiB", "cache-pause-wait" to "3",
        "tls-verify" to "yes", "tls-ca-file" to (certificates?.path ?: ""), "ytdl" to "no",
    )
    for ((name, value) in options) {
        val code = mpv.setOptionString(name, value)
        if (code < 0) Log.w("kplayer", "mpv option $name: $code")
    }
    mpv.init()
    return mpv
}

/** mpv, and what it says about the video. Without mpv (in tests) it only remembers. */
class Player(private val mpv: MPVLib?) : MPVLib.EventObserver, SurfaceHolder.Callback {
    var position by mutableDoubleStateOf(0.0)
        private set
    var duration by mutableDoubleStateOf(0.0)
        private set
    var paused by mutableStateOf(false)
        private set
    var waiting by mutableStateOf(true)
        private set
    var ended by mutableStateOf(false)
        private set
    /** The connection was lost, and it is being tried again. */
    var lost by mutableStateOf(false)
        private set
    /** The present video comes over the network. To be said before it is loaded. */
    var distant = false
    private val rescue = Rescue()
    @Volatile private var atEnd = false
    @Volatile private var seeking = false
    private var gaveUp = false
    /** Goes up with every video that has begun to play. */
    var loaded by mutableIntStateOf(0)
        private set
    /** Something of the present video has been on screen. */
    var playing by mutableStateOf(false)
        private set
    var problem by mutableStateOf<String?>(null)
    var tracks by mutableStateOf(emptyList<Track>())
        internal set
    var chapters by mutableStateOf(emptyList<Chapter>())
        internal set

    private var surface = false
    private var pending: Array<String>? = null
    private var closed = false
    /** Where a jump leads that mpv may not have made yet. */
    private var aim = 0.0
    private var aimed = 0L
    private var usualAgent = ""

    constructor(context: Context, certificates: File?, subScale: Float) : this(createMpv(context, certificates, subScale))

    init {
        if (mpv != null) {
            mpv.addObserver(this)
            mpv.observeProperty("time-pos", MpvFormat.MPV_FORMAT_DOUBLE)
            mpv.observeProperty("duration", MpvFormat.MPV_FORMAT_DOUBLE)
            for (flag in listOf("pause", "paused-for-cache", "eof-reached", "seeking")) mpv.observeProperty(flag, MpvFormat.MPV_FORMAT_FLAG)
            mpv.observeProperty("track-list/count", MpvFormat.MPV_FORMAT_INT64)
            for (name in listOf("sid", "aid")) mpv.observeProperty(name, MpvFormat.MPV_FORMAT_STRING)
            usualAgent = mpv.getPropertyString("user-agent") ?: ""
        }
    }

    @Synchronized
    private fun <T> use(what: MPVLib.() -> T): T? = if (closed) null else mpv?.what()

    /** `agent` and `referrer` are what some channels want to be told; they hold for this address only.
     *  Without `from` it begins where it wants: something live at its present. */
    fun load(address: String, headers: String, title: String, from: Double?, agent: String? = null, referrer: String? = null) {
        problem = null
        playing = false
        chapters = emptyList()
        aimed = 0
        ended = false
        atEnd = false
        lost = false
        gaveUp = false
        rescue.begin(from ?: 0.0)
        waiting = true
        position = from ?: 0.0
        duration = 0.0
        val load = arrayOf("loadfile", address, "replace", "-1", "start=${from ?: "none"}")
        use {
            setPropertyString("http-header-fields", headers)
            setPropertyString("user-agent", agent ?: usualAgent)
            setPropertyString("referrer", referrer ?: "")
            for (end in listOf("ab-loop-a", "ab-loop-b")) setPropertyString(end, "no")
            setPropertyString("force-media-title", title)
            setPropertyBoolean("pause", false)
            if (surface) command(load) else pending = load
        }
    }

    /** Gives up on what is loading. */
    fun stop() {
        waiting = false
        use {
            pending = null
            command(arrayOf("stop"))
        }
    }

    /** To be called often: goes on from the same place after the connection was lost. */
    fun keepConnected() {
        if (!distant || !atEnd || ended) return
        if (gaveUp) {
            if (paused) return
            gaveUp = false
            problem = null
            rescue.afresh()
        }
        when (rescue.end(duration, SystemClock.uptimeMillis())) {
            Rescue.Is.Ended -> {
                lost = false
                waiting = false
                ended = true
            }
            Rescue.Is.Lost -> {}
            Rescue.Is.Again -> {
                lost = true
                waiting = true
                // Without the first mpv would look for the place in what it has, and find the same end.
                use {
                    command(arrayOf("drop-buffers"))
                    command(arrayOf("seek", "${rescue.last}", "absolute+exact"))
                }
            }
            Rescue.Is.GaveUp -> {
                gaveUp = true
                lost = false
                waiting = false
                paused = true
                pause(true)
                problem = "Το βίντεο σταμάτησε πριν το τέλος του: η σύνδεση δεν επέστρεψε, ή το αρχείο δεν είναι ολόκληρο. Πάτα αναπαραγωγή για να ξαναδοκιμάσει."
            }
        }
    }

    fun pause(on: Boolean) = use { setPropertyBoolean("pause", on) }

    fun seek(to: Double) {
        position = to
        use { command(arrayOf("seek", "$to", "absolute")) }
    }

    /** Not exactly there, but soon: for a finger that has not decided yet. */
    fun peek(to: Double) = use { command(arrayOf("seek", "$to", "absolute+keyframes")) }

    fun step(by: Double) {
        val now = SystemClock.uptimeMillis()
        val from = if (aimed > 0 && now - aimed < 1000) aim else position
        aim = (from + by).coerceIn(0.0, if (duration > 0) duration else Double.MAX_VALUE)
        aimed = now
        seek(aim)
    }
    fun set(name: String, value: String) = use { setPropertyString(name, value) }
    fun number(name: String) = use { getPropertyDouble(name) } ?: 0.0
    /** One from a server is not waited for: until it arrives the whole app would stand still. */
    fun addSubtitle(file: String, select: Boolean, title: String, language: String) = use { command(addingSubtitle(file, select, title, language)) }

    fun reloadSubtitle(track: Track) = use { command(arrayOf("sub-reload", track.id)) }

    private fun readChapters() {
        chapters = use {
            (0 until (getPropertyInt("chapter-list/count") ?: 0)).map { i ->
                val title = getPropertyString("chapter-list/$i/title")?.ifBlank { null } ?: "Κεφάλαιο ${i + 1}"
                Chapter(title, getPropertyDouble("chapter-list/$i/time") ?: 0.0)
            }
        } ?: emptyList()
    }

    private fun readTracks() {
        tracks = use {
            (0 until (getPropertyInt("track-list/count") ?: 0)).map { i ->
                fun get(what: String) = getPropertyString("track-list/$i/$what") ?: ""
                Track(get("id"), get("type"), get("title"), get("lang"), get("codec"), get("selected") == "yes", get("external-filename"))
            }
        } ?: emptyList()
    }

    fun close() {
        mpv?.removeObserver(this)
        synchronized(this) { closed = true }
        // Without the lock: this waits for mpv's own thread, which may be waiting for the lock.
        mpv?.destroy()
    }

    override fun event(eventId: Int) {
        when (eventId) {
            MpvEvent.MPV_EVENT_FILE_LOADED -> {
                readTracks()
                readChapters()
                loaded++
            }
            MpvEvent.MPV_EVENT_PLAYBACK_RESTART -> {
                waiting = lost
                playing = true
            }
        }
    }

    override fun eventEndFile(reason: Int, error: Int) {
        if (reason == MpvEndFileReason.MPV_END_FILE_REASON_ERROR) {
            waiting = false
            problem = "Το βίντεο δεν άνοιξε. Ίσως χάθηκε η σύνδεση, ο server έχει πιστοποιητικό που δεν εμπιστεύεται το Android, ή το αρχείο δεν υποστηρίζεται. (mpv $error)"
        }
    }

    override fun eventProperty(property: String, value: Double) {
        when (property) {
            "time-pos" -> if (!distant || rescue.at(value, duration, seeking)) {
                position = value
                if (!atEnd && !seeking) lost = false
            }
            "duration" -> duration = value
        }
    }

    override fun eventProperty(property: String, value: Boolean) {
        when (property) {
            "pause" -> paused = value
            "paused-for-cache", "seeking" -> {
                if (property == "seeking") seeking = value
                waiting = value || lost
            }
            "eof-reached" -> {
                atEnd = value
                // Too early: `keepConnected` sees to it.
                ended = value && !(distant && rescue.early(duration))
            }
        }
    }

    override fun eventProperty(property: String, value: Long) = readTracks()
    override fun eventProperty(property: String, value: String) = readTracks()

    override fun surfaceCreated(holder: SurfaceHolder) {
        use {
            attachSurface(holder.surface)
            setOptionString("force-window", "yes")
            setPropertyString("vo", "gpu")
            surface = true
            pending?.let { command(it) }
            pending = null
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        use { setPropertyString("android-surface-size", "${width}x$height") }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        use {
            surface = false
            setPropertyString("vo", "null")
            setOptionString("force-window", "no")
            detachSurface()
        }
    }
}
