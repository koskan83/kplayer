package app.kplayer

import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.coerceIn
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay
import kotlin.math.abs
import kotlin.math.roundToInt

private const val NEXT_AFTER = 8
private val Dim = Color(0xB3000000)

@Composable
fun PlayerView(stage: Stage) {
    val (player, hud) = stage.player to stage.hud
    /** Where the finger is on the time line. */
    var dragged by remember { mutableStateOf<Float?>(null) }
    // With keys the first step back takes only the buttons away.
    BackHandler(hud.byKeys && hud.controls && player != null && !player.paused && !player.ended) { hud.controls = false }
    BackHandler(hud.panel != null) { hud.panel = hud.panel?.from }
    BackHandler(hud.help) { hud.help = false }
    BackHandler(hud.locked) {
        hud.unlock = true
        hud.say("Η οθόνη είναι κλειδωμένη. Πάτησε το λουκέτο για να ανοίξει.")
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        if (player != null) {
            LaunchedEffect(player.loaded) { if (player.loaded > 0) stage.fileLoaded() }
            LaunchedEffect(player.paused) { if (player.paused && !hud.locked) hud.controls = true }
            LaunchedEffect(hud.controls, player.paused, dragged, hud.panel, hud.pressed) {
                if (hud.controls && !player.paused && dragged == null && hud.panel == null) {
                    delay(4000)
                    hud.controls = false
                }
            }
            AndroidView({ SurfaceView(it).apply { holder.addCallback(player) } }, Modifier.fillMaxSize())
        }
        if (hud.small) return@Box
        val scope = rememberCoroutineScope()
        val sides = WindowInsets.systemGestures.asPaddingValues()
        val edge = maxOf(sides.calculateLeftPadding(LocalLayoutDirection.current), sides.calculateRightPadding(LocalLayoutDirection.current)).coerceIn(24.dp, 48.dp)
        Box(Modifier.fillMaxSize().fingers(player, edge, remember(stage) { VideoFingers(stage, scope) }))
        val channel = (stage.watch as? Watch.Channel)?.channel
        val problem = stage.message ?: player?.problem?.takeIf { channel == null }
            ?: "Η μετάδοση σταμάτησε.".takeIf { channel != null && player?.ended == true }
        if (problem == null && hud.seek == null && (player == null || player.waiting)) CircularProgressIndicator(Modifier.align(Alignment.Center))
        val free = hud.panel == null && hud.seek == null && hud.level == null && !hud.fast && !hud.help
        AnimatedVisibility(hud.controls && free, enter = fadeIn(), exit = fadeOut()) {
            Controls(stage, dragged) { dragged = it }
        }
        Marks(stage)
        Column(Modifier.align(Alignment.TopCenter).safeDrawingPadding().padding(top = 56.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            if (player?.lost == true) Bubble("Χάθηκε η σύνδεση. Το βίντεο συνεχίζει μόλις επιστρέψει…")
            if (stage.translation.isNotEmpty()) Bubble(stage.translation)
            problem?.let {
                Bubble(it, "Κλείσιμο", if (channel != null) "Ξανά" else null, { stage.watch?.let(stage::begin) }) {
                    stage.message = null
                    player?.problem = null
                }
            }
        }
        stage.following?.let { (next, alone) ->
            if (player?.ended == true && !stage.live) Following(stage, next, alone && stage.sleep != Sleep(null), Modifier.align(Alignment.BottomEnd))
        }
        if (player != null) hud.panel?.let { Side(stage, player, it) }
        if (hud.locked) Locked(stage)
        if (hud.help) Help(stage.live) { hud.help = false }
    }
}

@Composable
private fun Bubble(text: String, button: String? = null, second: String? = null, onSecond: () -> Unit = {}, onClick: () -> Unit = {}) =
    Surface(Modifier.padding(6.dp).widthIn(max = 520.dp), color = Raised.copy(alpha = 0.92f), shape = MaterialTheme.shapes.medium) {
        Row(Modifier.padding(horizontal = 14.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, Modifier.weight(1f, fill = false), style = MaterialTheme.typography.bodyMedium)
            if (second != null) TextButton(onSecond) { Text(second) }
            if (button != null) TextButton(onClick) { Text(button) }
        }
    }

/** What a gesture is doing now, large enough to be read from the corner of the eye. */
@Composable
private fun BoxScope.Marks(stage: Stage) {
    val hud = stage.hud
    LaunchedEffect(hud.note) {
        if (hud.note != null) {
            delay(1600)
            hud.note = null
        }
    }
    hud.jump?.let { JumpMark(it, Modifier.align(if (it.seconds < 0) Alignment.CenterStart else Alignment.CenterEnd)) { hud.jump = null } }
    hud.seek?.let { (from, to) ->
        Column(Modifier.align(Alignment.Center), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            Plate { Text(seekText(from, to), color = if (hud.cancelling) Faint else Color.White, style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold) }
            Plate {
                Text(if (hud.cancelling) "Άφησε για ακύρωση" else "Σύρε ψηλά για ακύρωση", color = if (hud.cancelling) Color.White else Faint, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    hud.level?.let { level ->
        // On the side where the finger is not.
        Plate(Modifier.align(if (level.volume) Alignment.CenterStart else Alignment.CenterEnd).safeDrawingPadding().padding(horizontal = 32.dp)) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Glyph(if (level.volume) R.drawable.volume else R.drawable.brightness, if (level.volume) "Ένταση" else "Φωτεινότητα")
                Box(Modifier.size(8.dp, 120.dp).clip(RoundedCornerShape(4.dp)).background(Color(0x40FFFFFF)), Alignment.BottomCenter) {
                    Box(Modifier.fillMaxWidth().fillMaxHeight(level.value.coerceAtMost(1f)).background(Accent))
                    // Above what the device gives by itself.
                    if (level.value > 1) Box(Modifier.fillMaxWidth().fillMaxHeight((level.value - 1).coerceAtMost(1f)).background(Color(0xFFFF9F43)))
                }
                Text("${(level.value * 100).roundToInt()}%", style = MaterialTheme.typography.titleMedium)
            }
        }
    }
    if (hud.fast) Plate(Modifier.align(Alignment.TopCenter).safeDrawingPadding().padding(top = 12.dp)) {
        Text("${speedText(maxOf(2.0, stage.store.speed))} ▶▶", fontWeight = FontWeight.SemiBold)
    }
    hud.note?.let { (text, _) ->
        Plate(Modifier.align(Alignment.Center).padding(32.dp).semantics { liveRegion = LiveRegionMode.Polite }) { Text(text, textAlign = TextAlign.Center) }
    }
}

@Composable
private fun Plate(modifier: Modifier = Modifier, content: @Composable () -> Unit) =
    Box(modifier.clip(RoundedCornerShape(12.dp)).background(Dim).padding(horizontal = 16.dp, vertical = 10.dp)) { content() }

/** A wave from the side that was tapped, and how far the taps have led together. */
@Composable
private fun JumpMark(jump: Jump, modifier: Modifier, done: () -> Unit) {
    val wave = remember { Animatable(0f) }
    LaunchedEffect(jump) {
        wave.snapTo(0f)
        wave.animateTo(1f, tween(350))
        delay(Jumps.TOGETHER - 350)
        done()
    }
    val left = jump.seconds < 0
    Box(
        modifier.fillMaxHeight().fillMaxWidth(0.36f).drawBehind {
            // Part of a large circle whose middle is outside the screen.
            val radius = size.height * 0.95f
            val x = if (left) size.width - radius else radius
            drawCircle(Color.White.copy(alpha = 0.10f), radius, Offset(x, size.height / 2))
            drawCircle(Color.White.copy(alpha = 0.16f * (1 - wave.value)), radius * wave.value, Offset(if (left) size.width * 0.4f else size.width * 0.6f, size.height / 2))
        },
        Alignment.Center,
    ) {
        Text("${if (left) "◀◀  −" else "+"}${abs(jump.seconds)} δευτ.${if (left) "" else "  ▶▶"}", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
    }
}

/** Takes every touch; only the small lock answers. */
@Composable
private fun Locked(stage: Stage) {
    val hud = stage.hud
    LaunchedEffect(hud.unlock) {
        if (hud.unlock) {
            delay(3000)
            hud.unlock = false
        }
    }
    Box(Modifier.fillMaxSize().pointerInput(Unit) { detectTapGestures { hud.unlock = !hud.unlock } }) {
        if (hud.unlock) {
            val focus = remember { FocusRequester() }
            FilledIconButton(
                { stage.lock(false) }, Modifier.align(Alignment.CenterStart).safeDrawingPadding().padding(start = 24.dp).size(56.dp).focusRequester(focus),
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = Dim),
            ) { Glyph(R.drawable.lock, "Ξεκλείδωμα") }
            LaunchedEffect(Unit) { if (hud.byKeys) focus.take() }
        }
    }
}

/** Shown by itself the first time only. */
@Composable
private fun Help(live: Boolean, close: () -> Unit) =
    Box(Modifier.fillMaxSize().background(Color(0xE6000000)).pointerInput(Unit) { detectTapGestures { close() } }) {
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()).safeDrawingPadding().padding(horizontal = 24.dp, vertical = 8.dp),
            Arrangement.spacedBy(8.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
        ) {
            Text("Χειρισμός με τα δάχτυλα", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
            val lines = listOf(
                "Ένα άγγιγμα" to "κουμπιά",
                if (live) "Σύρσιμο ← →" to "άλλο κανάλι" else "Σύρσιμο ← →" to "μετακίνηση στο βίντεο",
                "Σύρσιμο ↑ ↓ αριστερά" to "φωτεινότητα",
                "Σύρσιμο ↑ ↓ δεξιά" to "ένταση, ως 200%",
                if (live) "Διπλό άγγιγμα στη μέση" to "παύση" else "Διπλό άγγιγμα" to "πίσω · παύση · μπροστά",
                if (live) null else "Κράτημα" to "ταχύτητα 2× όσο κρατάς",
                "Τσίμπημα" to "ζουμ, με δύο δάχτυλα μετακίνηση",
            )
            for ((what, does) in lines.filterNotNull()) Row(Modifier.widthIn(max = 520.dp).fillMaxWidth(), Arrangement.spacedBy(16.dp)) {
                Text(what, Modifier.weight(1f), color = Accent, textAlign = TextAlign.End, style = MaterialTheme.typography.bodyMedium)
                Text(does, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            }
            Button(close) { Text("Εντάξει") }
            Text("Καθένα κλείνει από τις Ρυθμίσεις.", color = Faint, style = MaterialTheme.typography.bodySmall)
        }
    }

@Composable
private fun Following(stage: Stage, next: Watch, alone: Boolean, modifier: Modifier) {
    var left by remember(next) { mutableIntStateOf(NEXT_AFTER) }
    var called by remember(next) { mutableStateOf(!alone) }
    LaunchedEffect(next, called) {
        while (!called && left > 0) {
            delay(1000)
            left--
        }
        if (!called) stage.begin(next)
    }
    val title = when (next) {
        is Watch.Remote -> next.title
        is Watch.Local -> next.video.name.substringBeforeLast('.')
        is Watch.Network -> next.file.title
        is Watch.Shared, is Watch.Stream, is Watch.Channel -> ""
    }
    Surface(modifier.safeDrawingPadding().padding(24.dp).widthIn(max = 380.dp), color = Raised, shape = MaterialTheme.shapes.large) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
            Text(if (called) "Επόμενο" else "Επόμενο σε $left", color = Accent, style = MaterialTheme.typography.labelLarge)
            Text(title, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val focus = remember { FocusRequester() }
                LaunchedEffect(next) { if (stage.hud.byKeys) focus.take() }
                Button({ stage.begin(next) }, Modifier.focusRequester(focus)) { Text("Αναπαραγωγή") }
                if (!called) TextButton({ called = true }) { Text("Άκυρο") }
            }
        }
    }
}
