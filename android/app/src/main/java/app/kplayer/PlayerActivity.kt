package app.kplayer

import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Rational
import android.view.KeyEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.File
import kotlin.math.roundToInt

/** What to play. */
sealed interface Watch {
    /** From Jellyfin or Plex. */
    data class Remote(val id: String, val title: String) : Watch
    /** A video of this device, with the others of its folder. */
    data class Local(val video: Video, val folder: List<Video>) : Watch
    /** A video of another computer of the network, with the others of its folder. */
    class Network(val place: NetPlace, val file: NetFile, val folder: List<NetFile>) : Watch
    /** A file that the user or another app has handed over. */
    data class Shared(val uri: Uri) : Watch
    /** A video that Stremio has found. */
    data class Stream(val url: String) : Watch
    /** Something that is broadcast now, with the channels around it. */
    data class Channel(val channel: app.kplayer.Channel, val all: List<app.kplayer.Channel>) : Watch
}

/** Whether it has a place where it was left. */
val Watch.hasPlace get() = this !is Watch.Remote && this !is Watch.Channel

class PlayerActivity : ComponentActivity(), Stage {
    companion object {
        /** Handed over here instead of in the intent, which any other app could send. */
        var next: Watch? = null
        /** It was chosen while what is hidden could be seen. */
        var nextPrivate = false
        private const val REPORT_EVERY = 10_000L
        /** A channel that is there answers much sooner. Often the second time, when not the first. */
        private const val CHANNEL_WITHIN = 15_000L
        private const val CHANNEL_TRIES = 2
        private const val TOGGLE = "app.kplayer.TOGGLE"
    }

    private val app get() = application as KPlayer
    override val store get() = app.store
    override val hud = Hud()
    override var player by mutableStateOf<Player?>(null)
        private set
    override var watch by mutableStateOf<Watch?>(null)
        private set
    override var title by mutableStateOf("")
        private set
    override var previous by mutableStateOf<Watch?>(null)
        private set
    override var following by mutableStateOf<Pair<Watch, Boolean>?>(null)
        private set
    override var translation by mutableStateOf("")
        private set
    override var message by mutableStateOf<String?>(null)
    override var translating by mutableStateOf(false)
        private set
    override var sleep by mutableStateOf<Sleep?>(null)
    override val finding by lazy {
        SubSearch(lifecycleScope, { (store.openSubtitlesKey ?: "") to (store.subdlKey ?: "") }) { op, fields -> Core.askObject(op, *fields) }
    }
    /** What was watched from the servers before this. */
    private val came = mutableListOf<Watch.Remote>()
    /** Waits for a channel to begin. */
    private var patience: Job? = null
    /** How much louder than the device can. */
    private var boost = 1f
    private lateinit var session: MediaSession
    private var translated: String? = null
    /** Goes on with the next episode, when the user has asked for it once. */
    private var keepTranslating = false
    private var started = false
    private var private = false
    private var subtitles: List<JSONObject> = emptyList()
    private lateinit var audio: AudioManager
    private lateinit var focus: AudioFocusRequest

    /** Headphones were pulled out. */
    private val noisy = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) { player?.pause(true) }
    }

    /** The button of the small window. */
    private val pressed = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = toggle()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (Build.VERSION.SDK_INT >= 28) window.attributes = window.attributes.apply {
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        }
        WindowCompat.getInsetsController(window, window.decorView).run {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
        audio = getSystemService(AudioManager::class.java)
        focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build())
            .setOnAudioFocusChangeListener { if (it < 0) player?.pause(true) }
            .build()
        ContextCompat.registerReceiver(this, noisy, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED)
        ContextCompat.registerReceiver(this, pressed, IntentFilter(TOGGLE), ContextCompat.RECEIVER_NOT_EXPORTED)
        requestedOrientation = store.turn.wanted
        if (store.brightness >= 0) brightness = store.brightness
        session = MediaSession(this, "kplayer").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = act(Act.Play)
                override fun onPause() = act(Act.Pause)
                override fun onStop() = act(Act.Pause)
                override fun onSkipToNext() = act(Act.Next)
                override fun onSkipToPrevious() = act(Act.Previous)
                override fun onFastForward() = act(Act.Forward)
                override fun onRewind() = act(Act.Back)
            })
        }
        setContent { Look { PlayerView(this) } }
        val first = asked(intent) ?: return finish()
        lifecycleScope.launch {
            val certificates = app.certificates.await()
            player = try {
                Player(this@PlayerActivity, certificates, app.store.subScale)
            } catch (e: Exception) {
                message = e.message
                return@launch
            }
            aspect(store.aspect)
            begin(first)
            launch { snapshotFlow { player?.run { !paused && !ended } == true }.collect(::playingChanged) }
            launch { watchTime() }
            launch { watchTranslation() }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        asked(intent)?.let { if (player != null) begin(it) }
    }

    private fun asked(intent: Intent): Watch? {
        val uri = intent.data?.takeIf { intent.action == Intent.ACTION_VIEW && it.scheme == "content" }
        val asked = if (uri != null) Watch.Shared(uri) else next.also { next = null }
        if (asked != null) {
            private = uri == null && nextPrivate
            val secure = WindowManager.LayoutParams.FLAG_SECURE
            window.setFlags(if (private) secure else 0, secure)
        }
        return asked
    }

    /** By what a video is remembered on this device. */
    private fun name(watch: Watch) = when (watch) {
        is Watch.Remote -> watch.id
        is Watch.Local -> watch.video.path
        is Watch.Network -> watch.file.address
        is Watch.Shared -> watch.uri.toString()
        // Not the address itself: it may have a key of the user inside.
        is Watch.Stream -> "stream:" + sha256(watch.url)
        is Watch.Channel -> "channel:" + watch.channel.id
    }

    override fun begin(what: Watch) {
        leave()
        patience?.cancel()
        if (sleep == Sleep(null) && player?.ended == true) sleep = null
        val before = watch
        if (what !is Watch.Remote || before !is Watch.Remote) came.clear()
        else if (came.lastOrNull() == what) came.removeAt(came.lastIndex)
        else if (before != what) came += before
        watch = what
        previous = came.lastOrNull()
        following = null
        hud.loop = null
        if (hud.zoom.on) zoom(Zoom())
        player?.set("speed", if (what is Watch.Channel) "1" else "${store.speed}")
        subtitles = emptyList()
        player?.distant = what is Watch.Remote || what is Watch.Network || what is Watch.Stream
        // For mpv it is a file like any other, so it would not read ahead.
        player?.set("cache", if (what is Watch.Network) "yes" else "auto")
        message = null
        audio.requestAudioFocus(focus)
        when (what) {
            is Watch.Channel -> {
                val channel = what.channel
                title = channel.name
                if (!private) store.noteChannel(channel.id)
                channelBeside(what.all, channel, 1)?.let { following = Watch.Channel(it, what.all) to false }
                channelBeside(what.all, channel, -1)?.let { previous = Watch.Channel(it, what.all) }
                patience = lifecycleScope.launch {
                    repeat(CHANNEL_TRIES) { nth ->
                        val player = player ?: return@launch
                        player.load(channelAddress(channel.url, nth > 0), "", title, null, channel.agent, channel.referrer)
                        withTimeoutOrNull(CHANNEL_WITHIN) { while (!player.playing && player.problem == null) delay(100) }
                        if (player.playing) return@launch
                    }
                    player?.stop()
                    player?.problem = null
                    message = channelProblem(channel)
                }
            }
            is Watch.Remote -> {
                title = what.title
                finding.about(title, what.id)
                lifecycleScope.launch {
                    try {
                        // After the report about the video before it.
                        val stream = withContext(app.inOrder) { Core.askNow("stream", "id" to what.id) as JSONObject }
                        if (watch != what) return@launch
                        title = stream.getString("title")
                        finding.about(title, what.id)
                        val list = stream.getJSONArray("subtitles")
                        subtitles = (0 until list.length()).map(list::getJSONObject)
                        player?.load(stream.getString("url"), stream.getString("headers"), title, stream.getDouble("position"))
                        val next = runCatching { Core.ask("next", "id" to what.id) }.getOrNull() as? JSONObject
                        if (watch == what && next != null) following = Watch.Remote(next.getString("id"), next.getString("full")) to true
                    } catch (e: Problem) {
                        message = e.message
                    }
                }
            }
            is Watch.Local -> {
                title = what.video.name.substringBeforeLast('.')
                finding.about(what.video.name, null)
                val at = what.folder.indexOf(what.video)
                previous = what.folder.getOrNull(at - 1)?.let { Watch.Local(it, what.folder) }
                player?.load(what.video.path, "", title, app.store.position(what.video.path))
                what.folder.getOrNull(at + 1)?.let {
                    following = Watch.Local(it, what.folder) to isSequel(what.video.name, it.name)
                }
            }
            is Watch.Network -> {
                title = what.file.title
                finding.about(what.file.name, null)
                val at = what.folder.indexOf(what.file)
                fun beside(nth: Int) = what.folder.getOrNull(nth)?.let { Watch.Network(what.place, it, what.folder) }
                previous = beside(at - 1)
                following = beside(at + 1)?.let { it to isSequel(what.file.name, it.file.name) }
                lifecycleScope.launch {
                    try {
                        val (file, near) = withContext(Dispatchers.IO) {
                            val near = runCatching { Smb.subtitles(this@PlayerActivity, what.place, what.file) }.getOrDefault(emptyList())
                            Smb.open(this@PlayerActivity, what.place, what.file) to near
                        }
                        if (watch != what) return@launch file.close()
                        val best = near.firstOrNull { isGreek(it.second) } ?: near.firstOrNull()
                        subtitles = near.map { sub ->
                            JSONObject().put("url", sub.first.path).put("select", sub == best).put("title", sub.third).put("language", sub.second)
                        }
                        player?.load("fdclose://${file.detachFd()}", "", title, store.position(what.file.address))
                    } catch (e: Problem) {
                        if (watch == what) message = e.message
                    }
                }
            }
            is Watch.Stream -> {
                title = Uri.parse(what.url).lastPathSegment?.ifBlank { null } ?: "Stremio"
                finding.about(title, null)
                player?.load(what.url, "", title, app.store.position(name(what)))
            }
            is Watch.Shared -> try {
                title = displayName(what.uri) ?: "Βίντεο"
                finding.about(title, null)
                val file = contentResolver.openFileDescriptor(what.uri, "r") ?: throw Problem("Το αρχείο δεν άνοιξε.")
                player?.load("fdclose://${file.detachFd()}", "", title, app.store.position(what.uri.toString()))
            } catch (e: Exception) {
                message = "Το αρχείο δεν άνοιξε: ${e.message}"
            }
        }
    }

    private fun displayName(uri: Uri) =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }

    /** mpv has opened the file. */
    override fun fileLoaded() {
        started = true
        if (!store.helped && packageManager.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN) && !hud.small) {
            hud.help = true
            store.helped = true
        }
        val now = watch ?: return
        if (now is Watch.Channel) return
        // What the user has found for it another time comes before what the server would choose.
        val found = store.subtitles(name(now))
        found.forEachIndexed { i, s -> player?.addSubtitle(s.getString("file"), i == 0, s.optString("title"), s.optString("language")) }
        for (s in subtitles) player?.addSubtitle(s.getString("url"), s.getBoolean("select") && found.isEmpty(), s.optString("title"), s.optString("language"))
        report("started")
        val greek = player?.tracks.orEmpty().any { it.type == "sub" && isGreek(it.language) } ||
            (subtitles + found).any { isGreek(it.optString("language")) }
        if (keepTranslating && !greek) lifecycleScope.launch {
            // Subtitles from the server take a moment to arrive.
            delay(3000)
            if (!translating) translate()
        }
    }

    private fun report(what: String) {
        val (now, player) = (watch as? Watch.Remote ?: return) to (player ?: return)
        val fields = arrayOf("id" to now.id, "what" to what, "position" to player.position, "paused" to player.paused)
        app.scope.launch(app.inOrder) { runCatching { Core.askNow("report", *fields) } }
    }

    /** Remembers where the video was left. */
    private fun leave() {
        stopTranslating()
        val (now, player) = (watch ?: return) to (player ?: return)
        if (!started) return
        if (now is Watch.Remote) report("stopped") else if (now.hasPlace) app.store.note(name(now), player.position, player.duration)
        started = false
    }

    private suspend fun watchTime() {
        var (last, paused) = 0L to false
        while (lifecycleScope.isActive) {
            delay(500)
            val player = player ?: return
            player.keepConnected()
            val now = SystemClock.elapsedRealtime()
            if (sleep?.at?.let { now >= it } == true) {
                sleep = null
                player.pause(true)
                message = "Ο χρονοδιακόπτης ύπνου σταμάτησε το βίντεο."
            }
            if (started && (player.paused != paused || !paused && now - last >= REPORT_EVERY)) {
                last = now
                paused = player.paused
                watch?.takeIf { it.hasPlace }?.let { app.store.note(name(it), player.position, player.duration) }
                report("progress")
            }
        }
    }

    override fun translate() {
        val (player, now) = (player ?: return) to (watch ?: return)
        val key = app.store.geminiKey
        if (key == null) {
            message = "Βάλε πρώτα το κλειδί του Gemini στις Ρυθμίσεις."
            return
        }
        val subs = player.tracks.filter { it.type == "sub" }
        val track = subs[chooseToTranslate(subs).getOrElse { message = it.message; return }]
        val nth = subs.filter { it.file.isEmpty() }.indexOf(track).coerceAtLeast(0)
        translating = true
        keepTranslating = true
        message = null
        lifecycleScope.launch {
            try {
                val inside = if (now is Watch.Network && track.file.isEmpty()) withContext(Dispatchers.IO) { Smb.open(this@PlayerActivity, now.place, now.file).detachFd() } else null
                Core.ask(
                    "translate", "fd" to inside, "file" to track.file, "nth" to nth, "position" to player.position,
                    "id" to (now as? Watch.Remote)?.id, "path" to ((now as? Watch.Local)?.video?.path ?: (now as? Watch.Network)?.file?.name),
                    "model" to app.store.geminiModel, "key" to key,
                )
            } catch (e: Problem) {
                message = e.message
                translating = false
            }
        }
    }

    override fun cancelTranslation() {
        keepTranslating = false
        stopTranslating()
    }

    private fun stopTranslating() {
        translating = false
        translated = null
        translation = ""
        app.scope.launch(app.inOrder) { runCatching { Core.askNow("translate_stop") } }
    }

    private suspend fun watchTranslation() {
        while (lifecycleScope.isActive) {
            delay(700)
            val player = player ?: return
            if (!translating) continue
            val track = player.tracks.find { it.file == translated }
            val news = Core.ask("translate_poll", "position" to player.position, "shown" to (track == null || track.selected)) as? JSONObject ?: continue
            if (!translating) continue
            translation = news.optString("status")
            if (news.optBoolean("reload")) {
                val file = news.getString("file")
                translated = file
                if (track != null) player.reloadSubtitle(track) else player.addSubtitle(file, true, "Μετάφραση (Gemini)", "el")
            }
            news.text("error")?.let {
                message = it
                translating = false
            }
        }
    }

    /** A subtitle file that the user has picked; mpv can only read it from a place of ours. */
    override fun addSubtitle(uri: Uri) {
        val video = watch ?: return
        lifecycleScope.launch {
            try {
                val name = displayName(uri) ?: "subtitle.srt"
                val file = withContext(Dispatchers.IO) {
                    place(video, name).also { to -> contentResolver.openInputStream(uri)!!.use { from -> to.outputStream().use(from::copyTo) } }
                }
                use(video, file, "", name.substringBeforeLast('.'))
            } catch (e: Exception) {
                message = "Δεν άνοιξαν οι υπότιτλοι: ${e.message}"
            }
        }
    }

    /** Where the subtitles of a video stay, so that they are there the next time. */
    private fun place(video: Watch, name: String) =
        File(File(filesDir, "subtitles/${sha256(name(video)).take(24)}").apply { mkdirs() }, name.replace(Regex("""[\\/:*?"<>|]"""), "_").takeLast(120))

    private fun use(video: Watch, file: File, language: String, title: String) {
        store.noteSubtitle(name(video), file.path, language, title)
        if (watch == video) player?.addSubtitle(file.path, true, title, language)
    }

    override fun takeSubtitle(sub: SubFound) {
        val video = watch ?: return
        finding.take(sub) { file, language, title ->
            val kept = withContext(Dispatchers.IO) { File(file).copyTo(place(video, File(file).name), overwrite = true) }
            use(video, kept, language, title)
            hud.panel = null
            hud.say("Υπότιτλοι: ${languageName(language).ifEmpty { title }}")
        }
    }

    override var brightness: Float
        get() = window.attributes.screenBrightness.takeIf { it >= 0 }
            ?: (Settings.System.getInt(contentResolver, Settings.System.SCREEN_BRIGHTNESS, 128) / 255f).coerceIn(0f, 1f)
        // Not all the way down: some screens then show nothing at all.
        set(value) { window.attributes = window.attributes.apply { screenBrightness = value.coerceIn(0.01f, 1f) } }

    override fun usualBrightness() {
        store.brightness = -1f
        window.attributes = window.attributes.apply { screenBrightness = WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE }
    }

    override var loudness: Float
        get() = if (boost > 1) boost else audio.getStreamVolume(AudioManager.STREAM_MUSIC) / audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC).toFloat()
        set(value) {
            val most = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
            // Android does not allow it in some of its quiet modes.
            runCatching { audio.setStreamVolume(AudioManager.STREAM_MUSIC, (value.coerceIn(0f, 1f) * most).roundToInt(), 0) }
            boost = value.coerceIn(1f, 2f)
            player?.set("volume", "${mpvVolume(boost)}")
        }

    override fun turn(to: Turn) {
        store.turn = to
        requestedOrientation = to.wanted
        hud.say("Περιστροφή: ${to.title}")
    }

    override fun leaveScreen() = finish()

    private fun playingChanged(playing: Boolean) {
        // A paused video, or one that has ended, lets the screen go off.
        val keep = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
        window.setFlags(if (playing) keep else 0, keep)
        session.setPlaybackState(
            PlaybackState.Builder().setState(if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f)
                .setActions(
                    PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_STOP or
                        PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_SKIP_TO_PREVIOUS or PlaybackState.ACTION_FAST_FORWARD or PlaybackState.ACTION_REWIND,
                ).build(),
        )
        if (mayShrink) runCatching { setPictureInPictureParams(smallParams()) }
    }

    /** What is hidden must not stay on screen over other apps. */
    override val mayShrink get() = !private && packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)

    private fun smallParams(): PictureInPictureParams {
        // Android accepts nothing wider or taller.
        val shape = (player?.number("video-params/aspect")?.takeIf { it > 0 } ?: (16 / 9.0)).coerceIn(0.42, 2.38)
        val playing = player?.paused == false
        val text = if (playing) "Παύση" else "Αναπαραγωγή"
        val press = PendingIntent.getBroadcast(this, 0, Intent(TOGGLE).setPackage(packageName), PendingIntent.FLAG_IMMUTABLE)
        val button = RemoteAction(Icon.createWithResource(this, if (playing) R.drawable.pause else R.drawable.play), text, text, press)
        return PictureInPictureParams.Builder().setAspectRatio(Rational((shape * 1000).toInt(), 1000)).setActions(listOf(button)).build()
    }

    override fun shrink() {
        if (!mayShrink) return
        val done = runCatching { enterPictureInPictureMode(smallParams()) }.getOrDefault(false)
        if (!done) hud.say("Το μικρό παράθυρο είναι κλειστό στις ρυθμίσεις του Android.")
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        // An open panel may be asking for a file: that is not leaving.
        if (store.smallWindow && hud.panel == null && player?.run { playing && !paused && !ended } == true) shrink()
    }

    override fun onPictureInPictureModeChanged(small: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(small, newConfig)
        hud.small = small
        hud.panel = null
        hud.help = false
        // Closed by the user, or something that must not be there.
        if (if (small) private else lifecycle.currentState == Lifecycle.State.CREATED) finish()
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val (key, down) = event.keyCode to (event.action == KeyEvent.ACTION_DOWN)
        if (hud.small) return super.dispatchKeyEvent(event)
        if (key == KeyEvent.KEYCODE_VOLUME_DOWN && boost > 1) {
            if (down) {
                loudness = boost - 0.1f
                hud.say("Ένταση ${(boost * 100).roundToInt()}%")
            }
            return true
        }
        if (key in listOf(KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN, KeyEvent.KEYCODE_VOLUME_MUTE)) return super.dispatchKeyEvent(event)
        val act = actOf(key, hud.controls || hud.locked || player?.ended == true && !live && following != null, hud.panel != null || hud.locked, live)
        if (act != null) {
            if (down && (event.repeatCount == 0 || act == Act.Back || act == Act.Forward)) act(act)
            return true
        }
        if (down) {
            hud.byKeys = true
            hud.pressed++
        }
        if (hud.help) {
            if (!down) hud.help = false
            return true
        }
        if (hud.locked && !hud.unlock) {
            if (!down) hud.unlock = true
            return true
        }
        if (super.dispatchKeyEvent(event)) return true
        // Nothing had the focus.
        if (key != KeyEvent.KEYCODE_SPACE || hud.panel != null || hud.locked) return false
        if (down && event.repeatCount == 0) toggle()
        return true
    }

    override fun onStart() {
        super.onStart()
        session.isActive = true
    }

    override fun subScale(by: Float) {
        app.store.subScale = (Math.round((app.store.subScale + by) * 10) / 10f).coerceIn(0.5f, 3f)
        player?.set("sub-scale", "${app.store.subScale}")
    }

    override fun onStop() {
        super.onStop()
        session.isActive = false
        player?.pause(true)
        if (started) watch?.takeIf { it.hasPlace }?.let { app.store.note(name(it), player!!.position, player!!.duration) }
        // Whoever opens the app next must not find it here.
        if (private && !app.store.lock.open) finish()
    }

    override fun onDestroy() {
        super.onDestroy()
        leave()
        unregisterReceiver(noisy)
        unregisterReceiver(pressed)
        session.release()
        audio.abandonAudioFocusRequest(focus)
        player?.close()
        player = null
    }
}
