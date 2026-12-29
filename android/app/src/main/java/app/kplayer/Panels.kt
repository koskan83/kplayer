package app.kplayer

import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.selection.selectable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** At the side of a wide screen, at the bottom of a tall one, so that the picture can be seen meanwhile. */
@Composable
fun Side(stage: Stage, player: Player, panel: Panel) = BoxWithConstraints(Modifier.fillMaxSize()) {
    val tall = maxHeight > maxWidth
    val place = if (tall) Modifier.align(Alignment.BottomCenter).fillMaxWidth().heightIn(max = maxHeight * 0.65f)
    else Modifier.align(Alignment.CenterEnd).fillMaxHeight().width(340.dp)
    val edges = WindowInsets.safeDrawing.only(if (tall) WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal else WindowInsetsSides.Vertical + WindowInsetsSides.End)
    val hud = stage.hud
    Surface(place, color = Raised.copy(alpha = 0.97f)) {
        Column(Modifier.windowInsetsPadding(edges)) {
            Row(Modifier.padding(start = if (panel.from == null) 16.dp else 4.dp, end = 4.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                if (panel.from != null) IconButton({ hud.panel = panel.from }) { Glyph(R.drawable.back, "Πίσω στο «${panel.from.title}»") }
                Text(panel.title, Modifier.weight(1f), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                IconButton({ hud.panel = null }) { Glyph(R.drawable.close, "Κλείσιμο", tint = Faint) }
            }
            key(panel) {
                val focus = remember { FocusRequester() }
                LaunchedEffect(Unit) { if (hud.byKeys) focus.take() }
                Column(Modifier.focusRequester(focus).focusGroup().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp), Arrangement.spacedBy(6.dp)) {
                    when (panel) {
                        Panel.Subtitles -> Subtitles(stage, player)
                        Panel.Find -> Find(stage)
                        Panel.Audio -> Audio(player)
                        Panel.Speed -> Speed(stage)
                        Panel.More -> More(stage, player)
                        Panel.Chapters -> Chapters(player) { hud.panel = null }
                        Panel.Sleep -> SleepTimes(stage)
                    }
                }
            }
        }
    }
}

@Composable
private fun Choice(text: String, on: Boolean, onClick: () -> Unit) =
    Row(Modifier.fillMaxWidth().selectable(on, role = Role.RadioButton, onClick = onClick).heightIn(min = 48.dp).padding(horizontal = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        RadioButton(on, null)
        Text(text, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }

@Composable
private fun Entry(icon: Int, text: String, about: String = "", onClick: () -> Unit) =
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 48.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        Glyph(icon, null)
        Text(text, Modifier.weight(1f))
        if (about.isNotEmpty()) Text(about, color = Accent, style = MaterialTheme.typography.bodyMedium)
    }

@Composable
private fun Steps(text: String, less: () -> Unit, more: () -> Unit) = Row(verticalAlignment = Alignment.CenterVertically) {
    Text(text, Modifier.weight(1f))
    TextButton(less, Modifier.semantics { contentDescription = "Λιγότερο" }) { Text("−", style = MaterialTheme.typography.titleLarge) }
    TextButton(more, Modifier.semantics { contentDescription = "Περισσότερο" }) { Text("+", style = MaterialTheme.typography.titleLarge) }
}

/** How much earlier or later something comes than the picture. */
@Composable
private fun Shift(player: Player, property: String) {
    var delay by remember(player.loaded) { mutableDoubleStateOf(player.number(property)) }
    fun shift(by: Double) {
        delay = Math.round((delay + by) * 10) / 10.0
        player.set(property, "$delay")
    }
    Steps("Καθυστέρηση: ${"%.1f".format(delay)} δευτ.", { shift(-0.1) }, { shift(0.1) })
}

@Composable
private fun Subtitles(stage: Stage, player: Player) {
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> uri?.let(stage::addSubtitle) }
    val subs = player.tracks.filter { it.type == "sub" }
    Choice("Χωρίς υπότιτλους", subs.none { it.selected }) { player.set("sid", "no") }
    subs.forEach { Choice(it.name, it.selected) { player.set("sid", it.id) } }
    if (stage.live) return
    if (stage.translating) OutlinedButton({ stage.cancelTranslation() }, Modifier.fillMaxWidth()) { Text("Διακοπή μετάφρασης") }
    else Button({ stage.translate() }, Modifier.fillMaxWidth()) {
        Glyph(R.drawable.translate, null, Modifier.size(20.dp), Color(0xFF06192E))
        Text("Μετάφραση στα ελληνικά", Modifier.padding(start = 8.dp))
    }
    OutlinedButton({ stage.hud.panel = Panel.Find }, Modifier.fillMaxWidth()) {
        Glyph(R.drawable.search, null, Modifier.size(20.dp), Accent)
        Text("Αναζήτηση στο internet", Modifier.padding(start = 8.dp))
    }
    OutlinedButton({ pick.launch(arrayOf("*/*")) }, Modifier.fillMaxWidth()) { Text("Αρχείο υποτίτλων…") }
    Steps("Μέγεθος", { stage.subScale(-0.1f) }, { stage.subScale(0.1f) })
    Shift(player, "sub-delay")
}

@Composable
private fun Find(stage: Stage) {
    val find = stage.finding
    LaunchedEffect(find) { if (find.answer == null && !find.busy) find.search() }
    Typing(Modifier.fillMaxWidth()) { place -> OutlinedTextField(
        find.title, find::type, place.fillMaxWidth(), singleLine = true, label = { Text("Τίτλος") },
        trailingIcon = { IconButton(find::search) { Glyph(R.drawable.search, "Αναζήτηση") } },
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search), keyboardActions = KeyboardActions { find.search() },
    ) }
    if (find.busy) {
        LinearProgressIndicator(Modifier.fillMaxWidth())
        Text("Ψάχνει…", color = Faint)
    }
    find.problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
    val answer = find.answer ?: return
    for (text in answer.problems) Text(text, color = Color(0xFFFFB4A9), style = MaterialTheme.typography.bodySmall)
    if (answer.found.isEmpty()) Text("Δεν βρέθηκαν υπότιτλοι. Δοκίμασε άλλον τίτλο, π.χ. τον αγγλικό.", color = Faint)
    for (sub in answer.found) Row(
        Modifier.fillMaxWidth().clickable(enabled = find.taking == null) { stage.takeSubtitle(sub) }.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(sub.name.ifEmpty { answer.title }, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(listOf(languageName(sub.language), sub.provider).filter { it.isNotEmpty() }.joinToString(" · "), color = Faint, style = MaterialTheme.typography.bodySmall)
                if (sub.exact) Text("ίδια έκδοση", color = Color(0xFF7BD88F), style = MaterialTheme.typography.bodySmall)
            }
        }
        if (find.taking == sub) CircularProgressIndicator(Modifier.padding(start = 8.dp).size(20.dp), strokeWidth = 2.dp)
    }
}

@Composable
private fun Audio(player: Player) {
    val all = player.tracks.filter { it.type == "audio" }
    if (all.isEmpty()) Text("Δεν υπάρχει ήχος.", color = Faint)
    all.forEach { Choice(it.name, it.selected) { player.set("aid", it.id) } }
    Shift(player, "audio-delay")
}

@Composable
private fun Speed(stage: Stage) {
    var speed by remember { mutableDoubleStateOf(stage.store.speed) }
    fun change(to: Double) {
        speed = goodSpeed(to)
        stage.speed(speed)
    }
    Steps(speedText(speed), { change(speed - 0.05) }, { change(speed + 0.05) })
    Slider(speed.toFloat(), { change(it.toDouble()) }, Modifier.letsGo { forward -> change(speed + if (forward) 0.05 else -0.05) }.semantics { contentDescription = "Ταχύτητα" }, valueRange = SPEED_LEAST.toFloat()..SPEED_MOST.toFloat())
    @OptIn(ExperimentalLayoutApi::class)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (s in listOf(0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0)) FilterChip(speed == s, { change(s) }, { Text(speedText(s)) })
    }
}

@Composable
private fun More(stage: Stage, player: Player) {
    val hud = stage.hud
    if (player.chapters.isNotEmpty()) Entry(R.drawable.chapters, "Κεφάλαια", "${player.chapters.size}") { hud.panel = Panel.Chapters }
    Entry(R.drawable.timer, "Χρονοδιακόπτης ύπνου", stage.sleep?.let(::sleepText) ?: "") { hud.panel = Panel.Sleep }
    if (!stage.live) {
        val loop = hud.loop
        val state = if (loop == null) "" else "${clock(loop.first)} – ${loop.second?.let(::clock) ?: "…"}"
        Entry(R.drawable.repeat, if (loop == null) "Επανάληψη Α–Β: αρχή" else if (loop.second == null) "Επανάληψη Α–Β: τέλος" else "Επανάληψη Α–Β: διακοπή", state) {
            stage.loop()
            // Closed while the user waits for the end of the part.
            if (hud.loop?.second == null) hud.panel = null
        }
    }
    if (stage.store.brightness >= 0) Entry(R.drawable.brightness, "Φωτεινότητα της συσκευής", "τώρα ${(stage.brightness * 100).roundToInt()}%") {
        stage.usualBrightness()
        hud.panel = null
    }
    if (!byRemote) Entry(R.drawable.help, "Χειρισμός με τα δάχτυλα") {
        hud.panel = null
        hud.help = true
    }
}

fun sleepText(sleep: Sleep) =
    if (sleep.at == null) "στο τέλος" else "σε ${((sleep.at - SystemClock.elapsedRealtime()) / 60_000.0).coerceAtLeast(0.0).let { kotlin.math.ceil(it).toInt() }} λεπτά"

@Composable
private fun SleepTimes(stage: Stage) {
    fun choose(sleep: Sleep?) {
        stage.sleep = sleep
        stage.hud.panel = null
        stage.hud.say(if (sleep == null) "Χωρίς χρονοδιακόπτη" else "Θα σταματήσει ${sleepText(sleep)}")
    }
    Choice("Χωρίς", stage.sleep == null) { choose(null) }
    if (!stage.live) Choice("Στο τέλος του βίντεο", stage.sleep == Sleep(null)) { choose(Sleep(null)) }
    stage.sleep?.takeIf { it.at != null }?.let { Choice("Σταματάει ${sleepText(it)}", true) {} }
    for (minutes in listOf(15, 30, 45, 60, 90, 120)) Choice("Σε $minutes λεπτά", false) { choose(Sleep(SystemClock.elapsedRealtime() + minutes * 60_000L)) }
}

@Composable
private fun Chapters(player: Player, close: () -> Unit) {
    val now = player.chapters.indexOfLast { it.at <= player.position + 0.5 }
    player.chapters.forEachIndexed { i, chapter ->
        Choice("${clock(chapter.at)} · ${chapter.title}", i == now) {
            player.seek(chapter.at)
            close()
        }
    }
}
