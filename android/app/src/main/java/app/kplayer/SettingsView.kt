package app.kplayer

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun SettingsView(app: AppState) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp).widthIn(max = 640.dp),
        Arrangement.spacedBy(16.dp),
    ) {
        Text("Ρυθμίσεις", style = MaterialTheme.typography.headlineSmall)
        HiddenButton(hiddenThings(app), app.lock)
        ShownBox(app.switchedOff, app::switch)
        JellyfinBox(app)
        PlexBox(app)
        GesturesBox(app.store)
        SubtitlesBox(app.store)
        TvBox(app)
        GeminiBox(app.store)
        Box("Ενημερώσεις") {
            var on by remember { mutableStateOf(app.store.updates) }
            UpdateSettings(app.app.updates, on, { on = it; app.store.updates = it }, app::install)
        }
        Text(
            "kplayer ${BuildVersion.name} · ελεύθερο λογισμικό, GPL-3.0, χωρίς καμία εγγύηση.\n" +
                "Παίζει με το mpv. Δεν συνδέεται με το Jellyfin, το Plex, το YouTube, το Netflix, το Disney+, το Prime Video, το ERTFLIX, το Stremio ή την Google.",
            color = Faint, style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun Box(title: String, content: @Composable ColumnScope.() -> Unit) =
    Surface(color = Raised, shape = MaterialTheme.shapes.large) {
        Column(Modifier.fillMaxWidth().padding(16.dp), Arrangement.spacedBy(10.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            content()
        }
    }

/** Runs one request at a time and keeps what went wrong. */
private class Work(private val scope: kotlinx.coroutines.CoroutineScope) {
    var busy by mutableStateOf(false)
    var problem by mutableStateOf<String?>(null)

    fun run(what: suspend () -> Unit) {
        if (busy) return
        busy = true
        problem = null
        scope.launch {
            try {
                what()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem = e.message ?: "Κάτι πήγε στραβά."
            } finally {
                busy = false
            }
        }
    }
}

@Composable
private fun rememberWork(): Work {
    val scope = rememberCoroutineScope()
    return remember { Work(scope) }
}

@Composable
private fun State(work: Work) {
    if (work.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
    work.problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
}

@Composable
private fun Field(value: String, label: String, change: (String) -> Unit, secret: Boolean = false, type: KeyboardType = KeyboardType.Text) =
    Typing(Modifier.fillMaxWidth()) { place -> OutlinedTextField(
        value, change, place.fillMaxWidth(), label = { Text(label) }, singleLine = true,
        visualTransformation = if (secret) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
        keyboardOptions = KeyboardOptions(keyboardType = if (secret) KeyboardType.Password else type, autoCorrectEnabled = false),
    ) }

/** Asks every few seconds until the user has approved the code somewhere else. */
@Composable
private fun WaitForCode(code: String, how: String, poll: suspend () -> Boolean, failed: (String) -> Unit) {
    Text(code, style = MaterialTheme.typography.displaySmall, color = Accent, fontWeight = FontWeight.Bold)
    Text(how, color = Faint)
    LinearProgressIndicator(Modifier.fillMaxWidth())
    LaunchedEffect(code) {
        try {
            while (!poll()) delay(3000)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            failed(e.message ?: "Η σύνδεση δεν ολοκληρώθηκε.")
        }
    }
}

@Composable
fun ShownBox(off: Set<String>, switch: (String) -> Unit) = Box("Τι φαίνεται") {
    Text("Στη μπάρα και στην αναζήτηση παντού", color = Faint)
    for (tab in tabs) tab.key?.let { key -> Switched(tab.title, key !in off) { switch(key) } }
    Text("Στην αρχική του Jellyfin και του Plex", Modifier.padding(top = 6.dp), color = Faint)
    for (part in Part.entries) Switched(part.title, part.name !in off) { switch(part.name) }
}

@Composable
private fun JellyfinBox(app: AppState) = Box("Jellyfin") {
    val work = rememberWork()
    var session by remember(app.signedIn, app.notice) { mutableStateOf(app.store.jellyfin) }
    var address by remember { mutableStateOf(app.store.server) }
    var found by remember { mutableStateOf<JSONObject?>(null) }
    var code by remember { mutableStateOf<String?>(null) }
    var user by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    fun signedIn(answer: JSONObject) {
        app.store.jellyfin = answer
        app.store.server = answer.getString("url")
        session = answer
        found = null
        code = null
        password = ""
        app.signedInAgain()
    }
    val now = session
    if (now != null) {
        Text("${now.optString("user_name")} · ${now.optString("url")}", color = Faint)
        OutlinedButton({
            work.run {
                app.store.jellyfin = null
                session = null
                runCatching { Core.ask("jellyfin_sign_out") }
                app.signedInAgain()
            }
        }) { Text("Αποσύνδεση") }
        return@Box
    }
    val server = found
    if (server == null) {
        Field(address, "Διεύθυνση του server, π.χ. 192.168.1.10:8096", { address = it }, type = KeyboardType.Uri)
        Button({ work.run { found = Core.askObject("jellyfin_connect", "address" to address) } }, enabled = address.isNotBlank() && !work.busy) { Text("Συνέχεια") }
    } else {
        Text("${server.optString("name")} · ${server.optString("url")}", color = Faint)
        if (server.optString("url").startsWith("http://")) {
            Text("Η σύνδεση δεν είναι κρυπτογραφημένη. Χρησιμοποίησέ την μόνο στο δίκτυο του σπιτιού σου.", color = Faint, style = MaterialTheme.typography.bodySmall)
        }
        val waiting = code
        if (waiting != null) {
            WaitForCode(waiting, "Βάλε τον κωδικό στο Quick Connect, σε μια συσκευή όπου είσαι ήδη συνδεδεμένος.", {
                (Core.ask("jellyfin_quick_poll") as? JSONObject)?.also(::signedIn) != null
            }) { work.problem = it; code = null }
        } else {
            if (server.optBoolean("quick")) Button({ work.run { code = Core.ask("jellyfin_quick_start") as String } }, enabled = !work.busy) { Text("Quick Connect") }
            Field(user, "Όνομα χρήστη", { user = it })
            Field(password, "Κωδικός", { password = it }, secret = true)
            Button({ work.run { signedIn(Core.askObject("jellyfin_login", "user" to user, "password" to password)) } }, enabled = user.isNotBlank() && !work.busy) { Text("Σύνδεση") }
        }
        TextButton({ found = null; code = null }) { Text("Άλλος server") }
    }
    State(work)
}

@Composable
private fun PlexBox(app: AppState) = Box("Plex") {
    val work = rememberWork()
    var session by remember { mutableStateOf(app.store.plex) }
    var code by remember { mutableStateOf<String?>(null) }
    val (now, waiting) = session to code
    when {
        now != null -> {
            Text(now.optString("user_name"), color = Faint)
            OutlinedButton({
                work.run {
                    app.store.plex = null
                    session = null
                    runCatching { Core.ask("plex_sign_out") }
                    app.signedInAgain()
                }
            }) { Text("Αποσύνδεση") }
        }
        waiting != null -> {
            WaitForCode(waiting, "Άνοιξε το plex.tv/link σε οποιαδήποτε συσκευή και γράψε τον κωδικό.", {
                val answer = Core.ask("plex_poll") as? JSONObject
                if (answer != null) {
                    app.store.plex = answer.getJSONObject("session")
                    session = app.store.plex
                    code = null
                    app.signedInAgain(answer.text("problem"))
                }
                answer != null
            }) { work.problem = it; code = null }
            TextButton({ code = null }) { Text("Άκυρο") }
        }
        else -> Button({ work.run { code = Core.ask("plex_pin") as String } }, enabled = !work.busy) { Text("Σύνδεση με κωδικό") }
    }
    State(work)
}

@Composable
fun GesturesBox(store: Store) = Box("Χειρισμός του player") {
    for (gesture in Gesture.entries) {
        var on by remember { mutableStateOf(store.gesture(gesture)) }
        Switched(gesture.title, on) { on = it; store.setGesture(gesture, it) }
    }
    Text("Δευτερόλεπτα για κάθε διπλό άγγιγμα")
    var seconds by remember { mutableIntStateOf(store.jumpSeconds) }
    @OptIn(ExperimentalLayoutApi::class)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (s in listOf(5, 10, 15, 20, 30, 60)) FilterChip(seconds == s, { seconds = s; store.jumpSeconds = s }, { Text("$s") })
    }
    var small by remember { mutableStateOf(store.smallWindow) }
    Switched("Μικρό παράθυρο όταν φεύγεις ενώ παίζει βίντεο", small) { small = it; store.smallWindow = it }
}

@Composable
fun Switched(text: String, on: Boolean, change: (Boolean) -> Unit) =
    Row(Modifier.fillMaxWidth().toggleable(on, role = Role.Switch, onValueChange = change), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f))
        Switch(on, null)
    }

/** A key can be saved and deleted, but not seen again. */
@Composable
private fun KeyField(label: String, saved: () -> String?, save: (String?) -> Unit) {
    var has by remember { mutableStateOf(saved() != null) }
    var key by remember { mutableStateOf("") }
    if (has) {
        Text("$label: υπάρχει αποθηκευμένο κλειδί.")
        OutlinedButton({ save(null); has = false }) { Text("Διαγραφή κλειδιού") }
    } else {
        Field(key, label, { key = it }, secret = true)
        Button({ save(key.trim()); key = ""; has = saved() != null }, enabled = key.isNotBlank()) { Text("Αποθήκευση") }
    }
}

@Composable
private fun SubtitlesBox(store: Store) = Box("Αναζήτηση υποτίτλων") {
    Text("Δουλεύει και χωρίς κλειδί. Με δικό σου, δωρεάν κλειδί από το opensubtitles.com ή το subdl.com βρίσκει περισσότερα.", color = Faint)
    KeyField("Κλειδί OpenSubtitles.com", { store.openSubtitlesKey }) { store.openSubtitlesKey = it }
    KeyField("Κλειδί SubDL", { store.subdlKey }) { store.subdlKey = it }
}

/** Enough to tell the lists apart; the rest of the address may be a password. */
fun listName(address: String): String {
    val rest = address.substringAfter("://").substringBefore('?').substringBefore('#')
    val host = rest.substringBefore('/').substringAfterLast('@')
    val file = rest.substringAfter('/', "").substringAfterLast('/')
    return if (file.isEmpty()) host else "$host · $file"
}

@Composable
private fun TvBox(app: AppState) = Box("Λίστες καναλιών") {
    var lists by remember { mutableStateOf(app.store.tvLists) }
    var address by remember { mutableStateOf("") }
    fun change(to: List<String>) {
        app.store.tvLists = to
        lists = to
        app.tv.forget()
    }
    Text("Πρόσθεσε δικές σου λίστες M3U στα έτοιμα κανάλια της Τηλεόρασης. Πρόσθεσε μόνο λίστες που έχεις δικαίωμα να βλέπεις.", color = Faint)
    for (list in lists) Row(verticalAlignment = Alignment.CenterVertically) {
        Text(listName(list), Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        TextButton({ change(lists - list) }) { Text("Αφαίρεση") }
    }
    Field(address, "Διεύθυνση λίστας (https://…)", { address = it }, type = KeyboardType.Uri)
    val good = address.trim().let { (it.startsWith("https://") || it.startsWith("http://")) && it.substringAfter("://").isNotEmpty() && ' ' !in it }
    Button({ change((lists + address.trim()).distinct()); address = "" }, enabled = good) { Text("Προσθήκη") }
}

@Composable
private fun GeminiBox(store: Store) = Box("Μετάφραση υποτίτλων με το Gemini") {
    var model by remember { mutableStateOf(store.geminiModel) }
    Text("Το κείμενο των υποτίτλων στέλνεται στην Google, με δικό σου κλειδί από το aistudio.google.com.", color = Faint)
    KeyField("Κλειδί API", { store.geminiKey }) { store.geminiKey = it }
    Field(model, "Μοντέλο", { model = it; store.geminiModel = it })
}
