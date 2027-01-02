package app.kplayer

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import org.json.JSONArray

/** How far one site has come. */
sealed interface Answer {
    data object Waiting : Answer
    data object SignedOut : Answer
    data class Failed(val why: String) : Answer
    data class Of(val items: List<Found>) : Answer
}

/** Looks for the same words on this device, on the servers and on the sites. Each answers when it can. */
class Search(private val app: AppState, val term: String) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    var videos by mutableStateOf<List<Pair<Video, List<Video>>>>(emptyList())
        private set
    var channels by mutableStateOf<List<Channel>>(emptyList())
        private set
    var servers by mutableStateOf<List<Section>>(emptyList())
        private set
    var serverProblem by mutableStateOf<String?>(null)
        private set
    var serversBusy by mutableStateOf(app.signedIn)
        private set
    val sites = mutableStateMapOf<Site, Answer>()
    /** What is switched off is not asked either. */
    private val asked = Site.entries.filter { app.shows(Tab.Web(it)) }
    val nothing get() = !serversBusy && serverProblem == null && videos.isEmpty() && channels.isEmpty() && servers.isEmpty() &&
        sites.values.all { it is Answer.Of && it.items.isEmpty() || it == Answer.SignedOut }

    init {
        asked.forEach { sites[it] = Answer.Waiting }
        val hidden = app.outFolders
        if (app.shows(Tab.Device)) scope.launch {
            videos = withContext(Dispatchers.IO) {
                val every = if (mayReadVideos(app.activity)) runCatching { findVideos(app.activity) }.getOrDefault(emptyList()) else emptyList()
                val all = every.filter { it.folder !in hidden }
                all.filter { matches(it.name, term) }.map { video -> video to all.filter { it.folder == video.folder } }
            }
        }
        if (app.shows(Tab.Tv)) scope.launch {
            app.tv.load()
            channels = app.tv.channels.filter { matches(it.name, term) }
        }
        if (app.signedIn) scope.launch {
            try {
                app.restored.await()
                val page = readPage(Core.askObject("page", "place" to "search", "term" to term, "hidden" to JSONArray(app.outLibraries)))
                servers = page.sections
                serverProblem = page.problem ?: app.notice
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                serverProblem = e.message
            }
            serversBusy = false
        }
        // Each is a whole page in memory, so not all of them together.
        val together = Semaphore(2)
        asked.forEach { site -> scope.launch { together.withPermit { ask(site) } } }
    }

    private suspend fun ask(site: Site) {
        sites[site] = Answer.Waiting
        sites[site] = try {
            Answer.Of(findOnSite(app.activity, site, term))
        } catch (e: CancellationException) {
            throw e
        } catch (_: SignedOut) {
            Answer.SignedOut
        } catch (e: Exception) {
            Answer.Failed(e.message ?: "κάτι πήγε στραβά")
        }
    }

    fun again(site: Site) = scope.launch { ask(site) }
    fun stop() = scope.cancel()
}

@Composable
fun SearchView(app: AppState, search: Search) =
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (search.nothing) item { Text("Δεν βρέθηκε τίποτα.") }
        if (search.videos.isNotEmpty()) {
            item { Title(Gadget.here.title) }
            item {
                val room = roomFor(search.videos.map { textsOf(app, it.first) }, 208.dp)
                Line(search.videos) { (video, folder) -> VideoCard(app, video, folder, Modifier.width(208.dp), room) }
            }
        }
        if (search.channels.isNotEmpty()) {
            item { Title("Τηλεόραση") }
            item {
                Line(search.channels) { channel ->
                    ChannelCard(channel, channel.id in app.tv.favourites, { app.tv.toggle(channel) }, Modifier.width(160.dp)) { app.play(Watch.Channel(channel, search.channels)) }
                }
            }
        }
        if (search.serversBusy) item { Pending("Jellyfin και Plex") }
        search.serverProblem?.let { item { Text(it, color = MaterialTheme.colorScheme.error) } }
        for (section in search.servers) {
            item { Title(section.title) }
            item {
                val room = roomFor(section.items.map { textsOf(it, false) }, 116.dp)
                Line(section.items) { ItemCard(app, it, false, Modifier.width(116.dp), room) }
            }
        }
        for (site in Site.entries.filter { it in search.sites }) when (val answer = search.sites[site]) {
            null, Answer.Waiting -> item(site.name) { Pending(site.title) }
            Answer.SignedOut -> item(site.name) {
                Told("${site.title}: ψάχνει μόνο με λογαριασμό.", "Σύνδεση") {
                    // The search reads the page, so signing in to the site's own app would not help it.
                    app.openPage(site, site.home)
                }
            }
            is Answer.Failed -> item(site.name) {
                Column {
                    Told("${site.title}: ${answer.why}.", "Ξανά") { search.again(site) }
                    TextButton({ app.openSite(site, site.search(search.term)) }) { Text("Άνοιγμα στη σελίδα του") }
                }
            }
            is Answer.Of -> item(site.name) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Title(site.title, Modifier.weight(1f))
                        TextButton({ app.openSite(site, site.search(search.term)) }) { Text("Όλα") }
                    }
                    if (answer.items.isEmpty()) Text("Δεν βρέθηκε τίποτα.", color = Faint)
                    else {
                        val room = roomFor(answer.items.map { it.title to it.about }, widthFor(site))
                        Line(answer.items) { found -> FoundCard(app, site, found, room) }
                    }
                }
            }
        }
    }

/** Stremio has posters, the others landscape pictures. */
private fun widthFor(site: Site) = if (site == Site.Stremio) 116.dp else 208.dp

@Composable
private fun FoundCard(app: AppState, site: Site, found: Found, room: Dp) {
    val wide = site != Site.Stremio
    Card(found.title, found.about, wide, 0f, Modifier.width(widthFor(site)), { app.openSite(site, found.url) }, room) { place ->
        Picture(found.image ?: found.url, place, found.title) {
            found.image?.let(::download)?.let { decode(it, 480) }?.asImageBitmap()
        }
    }
}

@Composable
private fun Title(text: String, modifier: Modifier = Modifier) =
    Text(text, modifier, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)

@Composable
private fun <T> Line(all: List<T>, card: @Composable (T) -> Unit) =
    LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) { items(all) { card(it) } }

@Composable
private fun Pending(what: String) = Row(Modifier.padding(vertical = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
    Text("$what: ψάχνει…", color = Faint)
}

@Composable
private fun Told(text: String, button: String, onClick: () -> Unit) = Row(verticalAlignment = Alignment.CenterVertically) {
    Text(text, Modifier.weight(1f), color = Faint)
    TextButton(onClick) { Text(button) }
}
