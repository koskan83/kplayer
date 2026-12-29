package app.kplayer

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A folder that is open. */
class Stop(val place: NetPlace, val address: String) {
    var inside by mutableStateOf<Inside?>(null)
    var problem by mutableStateOf<String?>(null)
    val trail = Trail()
}

/** The places of the network that the user has added, and the way to the folder on screen. */
class Network(private val store: Store, private val list: (NetPlace, String) -> Inside = Smb::list) {
    var places by mutableStateOf(store.networkPlaces)
        private set
    val way = mutableStateListOf<Stop>()

    fun open(place: NetPlace, address: String = place.address) { way += Stop(place, address) }
    fun back() { way.removeAt(way.lastIndex) }

    suspend fun load(stop: Stop) {
        stop.problem = null
        try {
            stop.inside = withContext(Dispatchers.IO) { list(stop.place, stop.address) }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            stop.problem = e.message ?: "Κάτι πήγε στραβά."
        }
    }

    /** Keeps a place once it has answered. `before` is the one that it takes the place of. */
    suspend fun keep(place: NetPlace, before: NetPlace?) {
        withContext(Dispatchers.IO) { list(place, place.address) }
        val others = places.filter { it.address != place.address && it !== before }
        change(others + place)
    }

    fun remove(place: NetPlace) = change(places.filter { it !== place })

    private fun change(to: List<NetPlace>) {
        places = to.sortedWith { a, b -> naturalOrder(a.title, b.title) }
        store.networkPlaces = places
    }
}

private fun megabytes(bytes: Long) =
    if (bytes >= 1L shl 30) "%.1f GB".format(java.util.Locale.ROOT, bytes / (1 shl 30).toDouble()).replace('.', ',') else "${(bytes shr 20) + 1} MB"

/** `hidden` are all that the user has hidden, `out` those that must not be seen now. */
@Composable
fun NetworkView(net: Network, store: Store, hidden: Set<String>, out: Set<String>, fresh: Int, hide: (String) -> Unit, play: (Watch) -> Unit) {
    val stop = net.way.lastOrNull()
    if (stop == null) Places(net, store.lock, hidden, out, hide) else {
        val kept = rememberSaveableStateHolder()
        kept.SaveableStateProvider("${net.way.size} ${stop.address}") {
            CompositionLocalProvider(LocalTrail provides stop.trail) { key(stop) { FolderView(net, store, stop, fresh, play) } }
        }
    }
}

@Composable
private fun Places(net: Network, lock: Lock, hidden: Set<String>, out: Set<String>, hide: (String) -> Unit) {
    var editing by remember { mutableStateOf<NetPlace?>(null) }
    var adding by remember { mutableStateOf(false) }
    val seen = net.places.filter { it.address !in out }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Δίκτυο", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
            if (seen.isNotEmpty()) TextButton({ adding = true }) { Text("Προσθήκη") }
        }
        if (seen.isEmpty()) Notice(
            "Δες εδώ τα βίντεο που έχεις σε NAS ή σε κοινόχρηστο φάκελο άλλου υπολογιστή, στο ίδιο δίκτυο.", "Προσθήκη",
        ) { adding = true }
        else LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            items(seen, { it.address }) { place ->
                Surface(color = Raised, shape = MaterialTheme.shapes.large) {
                    Column(Modifier.fillMaxWidth()) {
                        Row(Modifier.fillMaxWidth().clickable { net.open(place) }.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Glyph(R.drawable.network, null, tint = Accent)
                            Column {
                                Text(place.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(place.address.trimEnd('/'), color = Faint, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                        Row(Modifier.padding(start = 16.dp, end = 8.dp, bottom = 4.dp)) {
                            TextButton({ editing = place }) { Text("Αλλαγή") }
                            HideButton(lock, place.address in hidden) { hide(place.address) }
                        }
                    }
                }
            }
        }
    }
    if (adding) PlaceDialog(net, null, {}) { adding = false }
    editing?.let { place -> PlaceDialog(net, place, { if (place.address in hidden) hide(place.address) }) { editing = null } }
}

@Composable
private fun PlaceDialog(net: Network, before: NetPlace?, removed: () -> Unit, close: () -> Unit) {
    var address by remember { mutableStateOf(before?.address?.trimEnd('/') ?: "") }
    var user by remember { mutableStateOf(before?.user ?: "") }
    // The one that is kept is not shown, not even how long it is.
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    fun save() {
        val clean = cleanAddress(address)
        if (clean == null) {
            problem = "Γράψε τη διεύθυνση όπως 192.168.1.10/video ή \\\\nas\\video."
            return
        }
        // Never sent to another computer than the one it was given for.
        val same = before != null && before.user == user.trim() && host(before.address) == host(clean)
        if (password.isEmpty() && before?.password?.isNotEmpty() == true && !same && user.isNotBlank()) {
            problem = "Γράψε ξανά τον κωδικό."
            return
        }
        val secret = if (password.isEmpty() && same) before.password else password
        busy = true
        problem = null
        scope.launch {
            try {
                net.keep(NetPlace(clean, user.trim(), secret), before)
                close()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem = e.message ?: "Κάτι πήγε στραβά."
            }
            busy = false
        }
    }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(if (before == null) "Δικτυακός φάκελος" else before.title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                Line(address, "Διεύθυνση, π.χ. 192.168.1.10/video", KeyboardType.Uri) { address = it }
                Text("Μόνο το όνομα ή το IP δείχνει όλους τους φακέλους του.", color = Faint, style = MaterialTheme.typography.bodySmall)
                Line(user, "Όνομα χρήστη (κενό για επισκέπτη)") { user = it }
                Line(password, if (before?.password.isNullOrEmpty()) "Κωδικός" else "Κωδικός (κενό: ο ίδιος)", KeyboardType.Password) { password = it }
                if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                if (before != null) TextButton({ removed(); net.remove(before); close() }) { Text("Αφαίρεση από τη λίστα") }
            }
        },
        confirmButton = { Button(::save, enabled = !busy && address.isNotBlank()) { Text("Σύνδεση") } },
        dismissButton = { TextButton(close) { Text("Άκυρο") } },
    )
}

private fun host(address: String) = address.substringAfter("://").substringBefore('/')

@Composable
private fun Line(value: String, label: String, type: KeyboardType = KeyboardType.Text, change: (String) -> Unit) = Typing(Modifier.fillMaxWidth()) { place -> OutlinedTextField(
    value, change, place.fillMaxWidth(), label = { Text(label) }, singleLine = true,
    visualTransformation = if (type == KeyboardType.Password) PasswordVisualTransformation() else VisualTransformation.None,
    keyboardOptions = KeyboardOptions(keyboardType = type, autoCorrectEnabled = false),
) }

@Composable
private fun FolderView(net: Network, store: Store, stop: Stop, fresh: Int, play: (Watch) -> Unit) {
    val context = LocalContext.current
    var again by remember { mutableIntStateOf(0) }
    LaunchedEffect(fresh, again) { net.load(stop) }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton({ net.back() }) { Glyph(R.drawable.back, "Πίσω") }
            Text(netName(stop.address), Modifier.weight(1f).padding(start = 4.dp), style = MaterialTheme.typography.titleLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        val (inside, problem) = stop.inside to stop.problem
        when {
            problem != null -> Notice(problem, "Ξανά") { again++ }
            inside == null -> Busy()
            inside.folders.isEmpty() && inside.videos.isEmpty() -> Notice("Δεν υπάρχουν βίντεο ή φάκελοι εδώ.")
            else -> LazyVerticalGrid(
                GridCells.Adaptive(168.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(inside.folders, { it.address }) { folder ->
                    Surface(color = Raised, shape = MaterialTheme.shapes.medium) {
                        Row(
                            Modifier.remembered(folder.address, folder == inside.folders.first()).fillMaxWidth().clickable { net.open(stop.place, folder.address) }.padding(horizontal = 14.dp, vertical = 16.dp),
                            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                        ) {
                            Glyph(R.drawable.folder, null, tint = Accent)
                            Text(folder.name, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
                if (inside.folders.isNotEmpty() && inside.videos.isNotEmpty()) item(span = { GridItemSpan(maxLineSpan) }) {
                    Text("Βίντεο", Modifier.padding(top = 8.dp), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
                items(inside.videos, { it.address }) { video ->
                    val at = remember(fresh, video) { store.position(video.address) }
                    val about = if (at > 0) "Συνέχεια από ${clock(at)}" else megabytes(video.size)
                    Card(video.title, about, true, 0f, Modifier.remembered(video.address, inside.folders.isEmpty() && video == inside.videos.first()), { play(Watch.Network(stop.place, video, inside.videos)) }) { place ->
                        Picture("network ${video.address} ${video.changed}", place, video.title) { Smb.picture(context, stop.place, video) }
                    }
                }
            }
        }
    }
}
