package app.kplayer

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

/** A station that broadcasts on the internet. */
data class Channel(
    val id: String, val name: String, val group: String, val logo: String?, val url: String, val agent: String?, val referrer: String?,
    val quality: String, val greeceOnly: Boolean, val partTime: Boolean,
)

/**
 * What to open; as in tv.rs of the desktop. After a few DASH channels mpv plays nothing more until it starts
 * again. The servers of ERT give the same as HLS; `again` asks for what the list says.
 */
fun channelAddress(url: String, again: Boolean): String {
    val start = url.removeSuffix("/index.mpd")
    return if (!again && start != url && "/bpk-tv/" in start) "$start/index.m3u8" else url
}

class ChannelsAnswer(val channels: List<Channel>, val problems: List<String>)

private val live = setOf("http", "https", "rtmp", "rtmps", "rtsp", "rtp", "udp", "srt", "mms", "mmsh")

/** Only addresses of the network: mpv would also open files of the device. */
fun readChannels(o: JSONObject): ChannelsAnswer {
    // One line, as it ends up in a header.
    fun line(text: String?) = text?.filter { it >= ' ' }?.trim()?.ifEmpty { null }
    val all = o.optJSONArray("channels").map {
        val url = it.optString("url")
        Channel(
            it.optString("id").ifEmpty { url }, it.optString("name").ifBlank { "Κανάλι" }, it.text("group")?.trim()?.ifEmpty { null } ?: "Άλλα",
            it.text("logo"), url, line(it.text("user_agent")), line(it.text("referrer")), it.text("quality") ?: "",
            it.optBoolean("geo_blocked"), it.optBoolean("part_time"),
        )
    }
    return ChannelsAnswer(all.filter { it.url.substringBefore("://", "").lowercase() in live }.distinctBy { it.id }, o.optJSONArray("problems").texts())
}

/** What the page shows, in order: the user's own first, then the groups as they come. */
fun channelSections(all: List<Channel>, favourites: Set<String>, last: List<String>, term: String, group: String?): List<Pair<String, List<Channel>>> {
    if (term.isNotBlank()) return listOf("" to all.filter { matches("${it.name} ${it.group}", term) }).filter { it.second.isNotEmpty() }
    if (group != null) return listOf(group to all.filter { it.group == group })
    val byId = all.associateBy { it.id }
    return (listOf("Αγαπημένα" to all.filter { it.id in favourites }, "Είδες τελευταία" to last.mapNotNull { byId[it] }) +
        all.groupBy { it.group }.toList()).filter { it.second.isNotEmpty() }
}

/** The channel before or after; the list is a circle. */
fun channelBeside(all: List<Channel>, now: Channel, by: Int): Channel? {
    val at = all.indexOfFirst { it.id == now.id }
    return if (at < 0 || all.size < 2) null else all[(at + by).mod(all.size)]
}

fun channelProblem(channel: Channel) = "Το κανάλι «${channel.name}» δεν ξεκίνησε. " + when {
    channel.greeceOnly -> "Παίζει μόνο με σύνδεση από την Ελλάδα."
    channel.partTime -> "Δεν εκπέμπει όλο το 24ωρο."
    else -> "Ίσως δεν εκπέμπει τώρα ή άλλαξε διεύθυνση."
}

/** All channels that are known, and what the user thinks of them. */
class Tv(private val store: Store, private val ask: Ask) {
    var channels by mutableStateOf(emptyList<Channel>())
        private set
    var problems by mutableStateOf(emptyList<String>())
        private set
    var busy by mutableStateOf(false)
        private set
    var favourites by mutableStateOf(store.tvFavourites)
        private set
    var last by mutableStateOf(store.tvLast)
        private set
    private var asked = false
    private val one = Mutex()

    /** Asks only the first time, unless something has changed. */
    suspend fun load(refresh: Boolean = false) = one.withLock {
        if (asked && !refresh) return@withLock
        busy = true
        try {
            val got = readChannels(ask("tv_channels", arrayOf("lists" to JSONArray(store.tvLists), "refresh" to refresh)))
            channels = got.channels
            problems = got.problems
            asked = got.channels.isNotEmpty()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // Old channels are better than none.
            problems = listOf(e.message ?: "Κάτι πήγε στραβά.")
        } finally {
            busy = false
        }
    }

    /** The user has other lists now. */
    fun forget() { asked = false }

    fun toggle(channel: Channel) {
        favourites = toggled(favourites, channel.id)
        store.tvFavourites = favourites
    }

    fun again() { last = store.tvLast }
}

@Composable
fun TvView(tv: Tv, play: (Watch.Channel) -> Unit) {
    var term by remember { mutableStateOf("") }
    var group by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(tv) { tv.load() }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Typing(Modifier.weight(1f)) { place -> OutlinedTextField(
                term, { term = it }, place.fillMaxWidth(), singleLine = true, shape = MaterialTheme.shapes.extraLarge,
                placeholder = { Text("Αναζήτηση καναλιού") },
                leadingIcon = { Glyph(R.drawable.search, null, tint = Faint) },
                trailingIcon = { if (term.isNotEmpty()) IconButton({ term = "" }) { Glyph(R.drawable.close, "Καθαρισμός", tint = Faint) } },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search), keyboardActions = KeyboardActions { keyboard?.hide() },
            ) }
            IconButton({ scope.launch { tv.load(true) } }, enabled = !tv.busy) { Glyph(R.drawable.reload, "Ανανέωση καναλιών") }
        }
        if (tv.busy && tv.channels.isNotEmpty()) LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp))
        val groups = remember(tv.channels) { tv.channels.map { it.group }.distinct() }
        if (group != null && group !in groups) group = null
        val sections = remember(tv.channels, tv.favourites, tv.last, term, group) { channelSections(tv.channels, tv.favourites, tv.last, term, group) }
        when {
            tv.channels.isEmpty() && tv.busy -> Busy()
            tv.channels.isEmpty() -> Notice(tv.problems.joinToString("\n").ifEmpty { "Δεν βρέθηκαν κανάλια." }, "Ξανά") { scope.launch { tv.load(true) } }
            else -> LazyVerticalGrid(
                GridCells.Adaptive(136.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 24.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (term.isBlank() && groups.size > 1) item(span = { GridItemSpan(maxLineSpan) }) {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        item { FilterChip(group == null, { group = null }, { Text("Όλα") }) }
                        items(groups) { FilterChip(group == it, { group = it }, { Text(it) }) }
                    }
                }
                if (byRemote) item(span = { GridItemSpan(maxLineSpan) }) { Text("Κράτα πατημένο το OK σε ένα κανάλι για τα αγαπημένα.", color = Faint, style = MaterialTheme.typography.bodySmall) }
                for (text in tv.problems) item(span = { GridItemSpan(maxLineSpan) }) { Text(text, color = MaterialTheme.colorScheme.error) }
                if (sections.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { Text("Κανένα κανάλι με αυτό το όνομα.", color = Faint) }
                for ((title, inside) in sections) {
                    if (title.isNotEmpty()) item(span = { GridItemSpan(maxLineSpan) }) {
                        Text(title, Modifier.padding(top = 6.dp), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    }
                    // The same channel may be in more than one place.
                    items(inside, { "$title\n${it.id}" }) { channel ->
                        ChannelCard(channel, channel.id in tv.favourites, { tv.toggle(channel) }) { play(Watch.Channel(channel, inside)) }
                    }
                }
            }
        }
    }
}

@Composable
fun ChannelCard(channel: Channel, liked: Boolean, like: (() -> Unit)?, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val context = LocalContext.current
    // With a remote the star cannot be reached inside the card.
    val press = if (byRemote && like != null) Modifier.combinedClickable(onLongClickLabel = "Αγαπημένο", onLongClick = like, onClick = onClick) else Modifier.clickable(onClick = onClick)
    Column(modifier.clip(RoundedCornerShape(10.dp)).then(press)) {
        Box(Modifier.fillMaxWidth().aspectRatio(16 / 9f).clip(RoundedCornerShape(10.dp))) {
            // Most logos are made for something brighter than our ground.
            Picture(
                "logo ${channel.logo}", Modifier.fillMaxSize(), channel.name, ContentScale.Fit, Color(0xFF353C4B), PaddingValues(14.dp),
                channel.logo?.let { address -> { logo(context, address) } },
            )
            if (channel.quality.isNotEmpty()) Badge(channel.quality, Modifier.align(Alignment.BottomEnd))
            if (byRemote) { if (liked) Glyph(R.drawable.star_on, "Αγαπημένο", Modifier.align(Alignment.TopEnd).padding(8.dp).size(20.dp), Color(0xFFFFC857)) }
            else if (like != null) IconButton(like, Modifier.align(Alignment.TopEnd)) {
                Glyph(if (liked) R.drawable.star_on else R.drawable.star, if (liked) "Αφαίρεση από τα αγαπημένα" else "Στα αγαπημένα", Modifier.size(20.dp), if (liked) Color(0xFFFFC857) else Faint)
            }
        }
        Text(channel.name, Modifier.padding(top = 6.dp), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        val about = if (channel.greeceOnly) "Μόνο στην Ελλάδα" else if (channel.partTime) "Όχι όλο το 24ωρο" else ""
        Text(about, Modifier.padding(bottom = 4.dp), color = if (channel.greeceOnly) Color(0xFFFFC857) else Faint, style = MaterialTheme.typography.bodySmall, maxLines = 1)
    }
}

@Composable
private fun Badge(text: String, modifier: Modifier) =
    Text(text, modifier.padding(6.dp).clip(RoundedCornerShape(4.dp)).background(Color(0xB3000000)).padding(horizontal = 5.dp, vertical = 1.dp), style = MaterialTheme.typography.labelSmall)
