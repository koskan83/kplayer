package app.kplayer

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

private val Dark = Color(0xFF06192E)

/** The buttons over the picture. Everything has to fit on a phone of 640×360 and of 360×640. */
@Composable
fun Controls(stage: Stage, dragged: Float?, drag: (Float?) -> Unit) {
    val (player, hud) = stage.player to stage.hud
    val shade = Color(0xB3000000)
    Box(Modifier.fillMaxSize().background(Brush.verticalGradient(0f to shade, 0.3f to Color.Transparent, 0.6f to Color.Transparent, 1f to shade))) {
        Column(Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 12.dp, vertical = 4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(stage::leaveScreen) { Glyph(R.drawable.back, "Πίσω") }
                Text(stage.title, Modifier.weight(1f).padding(horizontal = 4.dp), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (player == null) return@Row
                if (hud.zoom.on) TextButton({ stage.zoom(Zoom()) }) { Text("Χωρίς ζουμ") }
                if (stage.mayShrink) IconButton(stage::shrink) { Glyph(R.drawable.small_window, "Μικρό παράθυρο") }
                IconButton({ hud.panel = Panel.More }) { Glyph(R.drawable.more, "Περισσότερα") }
            }
            if (player == null) return@Column
            val line = remember { FocusRequester() }
            val seekable = !stage.live && player.duration > 0
            Row((if (seekable) Modifier.leadsTo(FocusDirection.Down, line) else Modifier).weight(1f).widthIn(max = 480.dp).fillMaxWidth().align(Alignment.CenterHorizontally), Arrangement.SpaceEvenly, Alignment.CenterVertically) {
                val (before, after) = stage.previous to stage.following?.first
                IconButton({ stage.go(false); hud.pressed++ }, enabled = before != null) {
                    Glyph(R.drawable.previous, if (stage.live) "Προηγούμενο κανάλι" else "Προηγούμενο", tint = Color.White.copy(alpha = if (before == null) 0.3f else 1f))
                }
                if (!stage.live) JumpButton(-stage.store.jumpSeconds, stage)
                val focus = remember { FocusRequester() }
                FilledIconButton({ stage.toggle() }, Modifier.size(68.dp).focusRequester(focus)) {
                    if (player.paused || player.ended) Glyph(R.drawable.play, "Αναπαραγωγή", Modifier.size(34.dp), Dark)
                    else Glyph(R.drawable.pause, "Παύση", Modifier.size(34.dp), Dark)
                }
                LaunchedEffect(Unit) { if (hud.byKeys) focus.take() }
                if (!stage.live) JumpButton(stage.store.jumpSeconds, stage)
                IconButton({ stage.go(true); hud.pressed++ }, enabled = after != null) {
                    Glyph(R.drawable.next, if (stage.live) "Επόμενο κανάλι" else "Επόμενο", tint = Color.White.copy(alpha = if (after == null) 0.3f else 1f))
                }
            }
            if (stage.live) LiveMark(Modifier.padding(start = 8.dp, bottom = 8.dp)) else TimeLine(stage, player, line, dragged, drag)
            Row((if (seekable) Modifier.leadsTo(FocusDirection.Up, line) else Modifier).fillMaxWidth().horizontalScroll(rememberScrollState())) {
                Tool(R.drawable.subtitles, "Υπότιτλοι") { hud.panel = Panel.Subtitles }
                Tool(R.drawable.audio, "Ήχος") { hud.panel = Panel.Audio }
                if (!stage.live) Tool(R.drawable.speed, if (stage.store.speed == 1.0) "Ταχύτητα" else speedText(stage.store.speed), "Ταχύτητα") { hud.panel = Panel.Speed }
                var aspect by remember { mutableStateOf(stage.store.aspect) }
                Tool(R.drawable.aspect, if (aspect == Aspect.Fit) "Εικόνα" else aspect.title, "Εικόνα: ${aspect.title}") {
                    aspect = aspect.next()
                    stage.aspect(aspect)
                    hud.say("Εικόνα: ${aspect.title}")
                    hud.pressed++
                }
                // A TV neither turns nor is touched by accident.
                if (byRemote) return@Row
                var turn by remember { mutableStateOf(stage.store.turn) }
                Tool(R.drawable.turn, turn.title, "Περιστροφή: ${turn.title}") {
                    turn = turn.next()
                    stage.turn(turn)
                    hud.pressed++
                }
                Tool(R.drawable.lock, "Κλείδωμα") { stage.lock(true) }
            }
        }
    }
}

@Composable
private fun JumpButton(seconds: Int, stage: Stage) {
    val text = "${if (seconds < 0) "−" else "+"}${kotlin.math.abs(seconds)}"
    TextButton({ stage.jump(seconds); stage.hud.pressed++ }, Modifier.semantics { contentDescription = "$text δευτερόλεπτα" }, contentPadding = PaddingValues(4.dp)) {
        Text(text, color = Color.White, style = MaterialTheme.typography.titleLarge)
    }
}

@Composable
private fun LiveMark(modifier: Modifier) =
    Text("ΖΩΝΤΑΝΑ", modifier.clip(RoundedCornerShape(4.dp)).background(Color(0xFFD63B3B)).padding(horizontal = 8.dp, vertical = 2.dp), style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Bold)

@Composable
private fun TimeLine(stage: Stage, player: Player, focus: FocusRequester, dragged: Float?, drag: (Float?) -> Unit) = Row(Modifier.height(44.dp), verticalAlignment = Alignment.CenterVertically) {
    var showLeft by remember { mutableStateOf(stage.store.showLeft) }
    var focused by remember { mutableStateOf(false) }
    val hudKeys = stage.hud.byKeys
    val at = dragged?.toDouble() ?: player.position
    Text(clock(at))
    Slider(
        at.toFloat(), drag,
        Modifier.weight(1f).letsGo { forward -> stage.jump(if (forward) stage.store.jumpSeconds else -stage.store.jumpSeconds) }
            .focusRequester(focus).onFocusChanged { focused = it.hasFocus }.background(Color.White.copy(alpha = if (focused && hudKeys) 0.25f else 0f), RoundedCornerShape(10.dp))
            .padding(horizontal = 12.dp).semantics { contentDescription = "Θέση στο βίντεο" },
        enabled = player.duration > 0, valueRange = 0f..player.duration.toFloat().coerceAtLeast(1f),
        onValueChangeFinished = { dragged?.let { player.seek(it.toDouble()) }; drag(null) },
    )
    Text(
        if (showLeft) "−${clock(player.duration - at)}" else clock(player.duration),
        Modifier.clickable(onClickLabel = "Εναλλαγή υπόλοιπου και συνόλου") { showLeft = !showLeft; stage.store.showLeft = showLeft }.padding(vertical = 10.dp),
    )
}

/** An icon with its name below, so that six of them are as wide as a phone. */
@Composable
private fun Tool(icon: Int, text: String, says: String = text, onClick: () -> Unit) = Column(
    Modifier.widthIn(min = 48.dp).clip(RoundedCornerShape(10.dp)).clickable(onClick = onClick).padding(horizontal = 2.dp, vertical = 6.dp).semantics(mergeDescendants = true) { contentDescription = says },
    Arrangement.spacedBy(2.dp), Alignment.CenterHorizontally,
) {
    Glyph(icon, null, Modifier.size(22.dp))
    Text(text, color = Color.White, style = MaterialTheme.typography.labelSmall, maxLines = 1)
}
