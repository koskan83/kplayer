package app.kplayer

import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.CookieManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import org.json.JSONArray

/** Everything that the bar leads to. */
sealed interface Tab {
    val title: String
    val icon: Int
    /** What it is remembered by when it is switched off; without one it always stays. */
    val key: String? get() = null

    data object Home : Tab {
        override val title = "Jellyfin"
        override val icon = R.drawable.server
    }
    data object Device : Tab {
        override val title get() = Gadget.here.title
        override val icon get() = Gadget.here.icon
        override val key = "device"
    }
    data object Network : Tab {
        override val title = "Δίκτυο"
        override val icon = R.drawable.network
        override val key = "network"
    }
    data object Tv : Tab {
        override val title = "Τηλεόραση"
        override val icon = R.drawable.tv
        override val key = "tv"
    }
    data class Web(val site: Site) : Tab {
        override val title = site.title
        override val icon = site.icon
        override val key = "site_${site.name}"
    }
    data object Settings : Tab {
        override val title = "Ρυθμίσεις"
        override val icon = R.drawable.settings
    }
}

val tabs = listOf(Tab.Home, Tab.Device, Tab.Network, Tab.Tv) + Site.entries.map(Tab::Web) + Tab.Settings

class AppState(val activity: MainActivity) {
    val app = activity.application as KPlayer
    val store = app.store
    var tab by mutableStateOf<Tab>(Tab.Home)
    val tv = Tv(store) { op, fields -> Core.askObject(op, *fields) }
    val network = Network(store)
    val pages = mutableStateListOf(Shown(Place.Home))
    /** Changes when what is on screen should be asked for again. */
    var fresh by mutableIntStateOf(0)
    var signedIn by mutableStateOf(store.jellyfin != null || store.plex != null)
    /** What the library is called: where it comes from. */
    var library by mutableStateOf(libraryName())
        private set
    /** Servers that did not answer. */
    var notice by mutableStateOf<String?>(null)
    var restored: Deferred<Unit> = restore()
        private set

    private fun libraryName() = if (store.plex == null) "Jellyfin" else if (store.jellyfin == null) "Plex" else "Jellyfin · Plex"

    private fun restore() = app.scope.async {
        if (!signedIn) return@async
        val answer = runCatching { Core.askObject("restore", "jellyfin" to store.jellyfin, "plex" to store.plex) }
        val problems = answer.getOrNull()?.optJSONArray("problems") ?: JSONArray()
        notice = (0 until problems.length()).joinToString("\n") { problems.getString(it) }.ifEmpty { answer.exceptionOrNull()?.message }
    }

    /** Also looks for the servers again. */
    fun retry() {
        restored = restore()
        fresh++
    }

    fun signedInAgain(problem: String? = null) {
        signedIn = store.jellyfin != null || store.plex != null
        library = libraryName()
        notice = problem
        begin()
    }

    /** The server no longer accepts the sign-in. */
    fun forgetJellyfin() {
        store.jellyfin = null
        signedInAgain("Το Jellyfin ζητάει να συνδεθείς ξανά, από τις Ρυθμίσεις.")
    }

    var switchedOff by mutableStateOf(store.switchedOff)
        private set

    fun shows(tab: Tab) = tab.key !in switchedOff

    fun switch(key: String) {
        switchedOff = toggled(switchedOff, key)
        store.switchedOff = switchedOff
        // Its page would go on taking memory.
        Site.entries.filter { !shows(Tab.Web(it)) }.forEach(activity::closeSite)
    }

    var hiddenFolders by mutableStateOf(store.hiddenFolders)
        private set
    var hiddenLibraries by mutableStateOf(store.hiddenLibraries)
        private set

    fun toggleFolder(name: String) {
        hiddenFolders = toggled(hiddenFolders, name)
        store.hiddenFolders = hiddenFolders
        toggled()
    }

    fun toggleLibrary(id: String) {
        hiddenLibraries = toggled(hiddenLibraries, id)
        store.hiddenLibraries = hiddenLibraries
        toggled()
        fresh++
    }

    /** With nothing left to protect, what is hidden next should go away at once. */
    private fun toggled() { if (hiddenFolders.isEmpty() && hiddenLibraries.isEmpty()) lock.close() }

    val lock = store.lock
    /** What must not be seen now. */
    val outFolders get() = if (lock.open) emptySet() else hiddenFolders
    val outLibraries get() = if (lock.open) emptySet() else hiddenLibraries

    /** Pages that are open may show what was hidden. */
    fun begin() {
        pages.forEach { it.search?.stop() }
        pages.clear()
        if (network.way.firstOrNull()?.place?.address in hiddenFolders) network.way.clear()
        pages += Shown(Place.Home)
        fresh++
    }

    fun open(item: Item) = open(item.id, item.full.ifEmpty { item.title })
    fun open(id: String, title: String) { pages += Shown(Place.Of(id, title)) }

    fun search(term: String) {
        if (pages.last().place is Place.Search) back()
        pages += Shown(Place.Search(term))
    }

    fun back() { if (pages.size > 1) pages.removeAt(pages.lastIndex).search?.stop() }

    /** Shows something on the page of a site, inside the app. */
    fun openSite(site: Site, url: String) {
        activity.site(site, url)
        tab = Tab.Web(site)
    }

    /** Episodes and things already begun play at once; the rest have a page of their own. */
    fun choose(item: Item, wide: Boolean) = if (item.playable && wide) play(item) else open(item)

    fun play(item: Item) = play(Watch.Remote(item.id, item.full))

    fun play(what: Watch) {
        PlayerActivity.next = what
        PlayerActivity.nextPrivate = lock.open
        activity.startActivity(Intent(activity, PlayerActivity::class.java))
    }
}

class MainActivity : ComponentActivity() {
    private lateinit var state: AppState
    private val sites = mutableStateMapOf<Site, SitePage>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        state = AppState(this)
        state.lock.closed = state::begin
        setContent { Look { Shell(state) } }
    }

    override fun onResume() {
        super.onResume()
        (state.tab as? Tab.Web)?.let { sites[it.site]?.wake() }
        // Positions have changed if something was watched.
        state.fresh++
        state.tv.again()
    }

    override fun onPause() {
        super.onPause()
        sites.values.forEach { it.rest() }
        CookieManager.getInstance().flush()
    }

    override fun onDestroy() {
        super.onDestroy()
        state.lock.closed = {}
        state.pages.forEach { it.search?.stop() }
        sites.values.forEach { it.view.destroy() }
    }

    /** The page of a site, sent to an address if there is one. */
    fun site(site: Site, url: String? = null): SitePage {
        sites[site]?.let { page ->
            if (url != null) page.open(url)
            return page
        }
        return SitePage(this, site, url ?: site.home).also { sites[site] = it }
    }

    fun play(what: Watch) = state.play(what)

    fun closeSite(site: Site) {
        val page = sites.remove(site) ?: return
        page.back()
        (page.view.parent as? ViewGroup)?.removeView(page.view)
        page.view.destroy()
        if (state.tab == Tab.Web(site)) state.tab = Tab.Home
    }
}

@Composable
private fun Shell(state: AppState) {
    // Kept out of the pictures of the recent apps, and of screenshots.
    LaunchedEffect(state.lock.open) {
        val secure = WindowManager.LayoutParams.FLAG_SECURE
        state.activity.window.setFlags(if (state.lock.open) secure else 0, secure)
    }
    val sideways = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    BackHandler(state.tab == Tab.Home && state.pages.size > 1) { state.back() }
    BackHandler(state.tab == Tab.Network) { if (state.network.way.isEmpty()) state.tab = Tab.Home else state.network.back() }
    BackHandler(state.tab == Tab.Device || state.tab == Tab.Tv || state.tab == Tab.Settings) { state.tab = Tab.Home }
    val content: @Composable (Modifier) -> Unit = { place ->
        Box(place) {
            when (val tab = state.tab) {
                Tab.Home -> Library(state)
                Tab.Device -> DeviceVideos(state)
                Tab.Network -> Column {
                    if (state.network.way.isEmpty()) HiddenButton(hiddenThings(state), state.lock, Modifier.padding(horizontal = 16.dp))
                    NetworkView(state.network, state.store, state.hiddenFolders, state.outFolders, state.fresh, state::toggleFolder, state::play)
                }
                Tab.Tv -> TvView(state.tv, state::play)
                Tab.Settings -> SettingsView(state)
                is Tab.Web -> {
                    // Made after this frame: a page changes what is on screen while it is being made.
                    var page by remember(tab) { mutableStateOf<SitePage?>(null) }
                    LaunchedEffect(tab) { page = state.activity.site(tab.site) }
                    page?.let { SiteView(it) { state.tab = Tab.Home } }
                }
            }
        }
    }
    val inset = Modifier.fillMaxSize().background(Ground).safeDrawingPadding()
    if (sideways) Row(inset) {
        Column(Modifier.width(92.dp).fillMaxHeight().background(Raised).verticalScroll(rememberScrollState())) {
            tabs.filter(state::shows).forEach { TabButton(state, it, Modifier.fillMaxWidth()) }
        }
        content(Modifier.weight(1f).fillMaxHeight())
    } else Column(inset) {
        content(Modifier.weight(1f).fillMaxWidth())
        Row(Modifier.fillMaxWidth().background(Raised).horizontalScroll(rememberScrollState())) {
            tabs.filter(state::shows).forEach { TabButton(state, it, Modifier.widthIn(min = 76.dp)) }
        }
    }
}

@Composable
private fun TabButton(state: AppState, tab: Tab, modifier: Modifier) {
    val on = state.tab == tab
    val title = if (tab == Tab.Home) state.library else tab.title
    val icon = if (tab == Tab.Home && state.library == "Plex") R.drawable.plex else tab.icon
    val press = {
        // Pressing it again leads back to its beginning.
        if (on && tab == Tab.Network) state.network.way.clear()
        if (on && tab == Tab.Home) while (state.pages.size > 1) state.back()
        state.tab = tab
    }
    Column(modifier.clickable(onClick = press).padding(horizontal = 6.dp, vertical = 8.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        Box(Modifier.clip(MaterialTheme.shapes.large).background(if (on) Accent.copy(alpha = 0.25f) else Raised).padding(horizontal = 14.dp, vertical = 3.dp)) {
            Glyph(icon, null, tint = if (on) Accent else Faint)
        }
        Text(title, color = if (on) Accent else Faint, style = MaterialTheme.typography.labelSmall, maxLines = 1)
    }
}
