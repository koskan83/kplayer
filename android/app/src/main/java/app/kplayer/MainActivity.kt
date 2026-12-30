package app.kplayer

import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.res.Configuration
import android.os.Bundle
import android.view.ViewGroup
import android.view.KeyEvent
import android.view.WindowManager
import android.webkit.CookieManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import org.json.JSONArray
import java.io.File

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
    /** The button of the open tab: the way back to the menu, with a remote. */
    val menu = FocusRequester()
    /** The page came from the menu, which keeps the focus. */
    var fromMenu = false
    /** Of the page on screen. */
    val trail get() = when (tab) {
        Tab.Home -> pages.last().trail
        Tab.Network -> network.way.lastOrNull()?.trail
        else -> null
    }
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

    /** Shows something of a site: in its own app, where a TV needs that, or else on its page. */
    fun openSite(site: Site, url: String) { if (!openOwnApp(activity, site, url)) openPage(site, url) }

    /** Shows something on the page of a site, inside the app. */
    fun openPage(site: Site, url: String) {
        activity.site(site, url)
        tab = Tab.Web(site)
    }

    /** Episodes and things already begun play at once; the rest have a page of their own. */
    fun choose(item: Item, wide: Boolean) = if (item.playable && wide) play(item) else open(item)

    fun install(file: String) {
        // Some TV boxes have nothing that could do it.
        try {
            activity.startActivity(installer(activity, File(file)))
        } catch (e: ActivityNotFoundException) {
            notice = "Η συσκευή δεν μπορεί να εγκαταστήσει τη νέα έκδοση από εδώ."
        }
    }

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
    private val pointer by lazy { Pointer(this) }
    private var backHeld = false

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
        // A build for trying things out is not replaced.
        val trial = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        if (state.store.updates && !trial) state.app.updates.lookByItself()
    }

    override fun onPause() {
        super.onPause()
        pointer.rest()
        sites.values.forEach { it.rest() }
        CookieManager.getInstance().flush()
    }

    override fun onDestroy() {
        super.onDestroy()
        state.lock.closed = {}
        state.pages.forEach { it.search?.stop() }
        sites.values.forEach { it.view.destroy() }
    }

    /** From a page of a site to the buttons of the app. */
    fun toMenu() {
        pointer.rest()
        (state.tab as? Tab.Web)?.let { sites[it.site]?.leave() }
        runCatching { state.menu.requestFocus() }
    }

    /** The menu has the focus now. */
    fun inMenu() {
        pointer.rest()
        (state.tab as? Tab.Web)?.let { sites[it.site]?.focused = false }
        state.trail?.wanted = false
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val page = (state.tab as? Tab.Web)?.let { sites[it.site] }
        if (!byRemote || page == null) return super.dispatchKeyEvent(event)
        if (event.keyCode == KeyEvent.KEYCODE_BACK) {
            // Held: out at once, however many pages have been opened.
            if (event.action == KeyEvent.ACTION_DOWN) {
                if (event.repeatCount == 0) backHeld = false
                else if (!backHeld) {
                    backHeld = true
                    toMenu()
                }
            }
            return if (backHeld) true else super.dispatchKeyEvent(event)
        }
        if (page.fills && !pointer.visible && page.playerKey(event)) return true
        if (!page.pointed || page.outside != null) return super.dispatchKeyEvent(event)
        return pointer.key(event, page.surface) { key ->
            if (page.fills) return@key false
            if (key == KeyEvent.KEYCODE_DPAD_LEFT) toMenu()
            else page.whenAtTop(pointer.place(page.surface)) {
                pointer.rest()
                page.leave()
                runCatching { page.bar.requestFocus() }
            }
            key == KeyEvent.KEYCODE_DPAD_LEFT
        } || super.dispatchKeyEvent(event)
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
    var inMenu by remember { mutableStateOf(false) }
    BackHandler(state.tab == Tab.Home && state.pages.size > 1) { state.back() }
    BackHandler(state.tab == Tab.Network) { if (state.network.way.isEmpty()) state.tab = Tab.Home else state.network.back() }
    BackHandler(state.tab == Tab.Device || state.tab == Tab.Tv || state.tab == Tab.Settings) { state.tab = Tab.Home }
    // With a remote the first step out of a tab is the menu.
    val deeper = state.tab == Tab.Home && state.pages.size > 1 || state.tab == Tab.Network && state.network.way.isNotEmpty()
    BackHandler(byRemote && !inMenu && !deeper) { runCatching { state.menu.requestFocus() } }
    BackHandler(byRemote && inMenu && state.tab != Tab.Home) {
        state.fromMenu = true
        state.tab = Tab.Home
    }
    val inside = remember { FocusRequester() }
    var insideHas by remember { mutableStateOf(false) }
    if (byRemote) {
        LaunchedEffect(Unit) { state.menu.take() }
        var first by remember { mutableStateOf(true) }
        // What had the focus is gone together with its page.
        LaunchedEffect(state.tab, state.pages.last(), state.network.way.lastOrNull()) {
            val site = (state.tab as? Tab.Web)?.site
            val stay = first || state.fromMenu && site == null
            first = false
            state.fromMenu = false
            if (stay) return@LaunchedEffect
            state.trail?.wanted = true
            // What the page wants to have the focus comes before its first button.
            delay(150)
            repeat(20) {
                if (insideHas) return@LaunchedEffect
                runCatching { (if (site != null) state.activity.site(site).web else inside).requestFocus() }
                delay(100)
            }
        }
    }
    val content: @Composable (Modifier) -> Unit = { place ->
        Box(place.focusRequester(inside).onFocusChanged { insideHas = it.hasFocus }.focusGroup()) {
            when (val tab = state.tab) {
                Tab.Home -> Column {
                    UpdateLine(state.app.updates, state::install)
                    Library(state)
                }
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
                    page?.let { SiteView(it, !inMenu) { if (byRemote) state.activity.toMenu() else state.tab = Tab.Home } }
                }
            }
        }
    }
    val inset = Modifier.fillMaxSize().background(Ground).safeDrawingPadding()
    // Coming from the side leads to the open tab, not to whichever is nearest.
    val rail = if (!byRemote) Modifier else Modifier.onFocusChanged {
        inMenu = it.hasFocus
        if (inMenu) state.activity.inMenu()
    }
        .focusProperties { onEnter = { state.menu.requestFocus() } }.focusGroup()
    if (sideways) Row(inset) {
        Column(rail.width(92.dp).fillMaxHeight().background(Raised).verticalScroll(rememberScrollState())) {
            tabs.filter(state::shows).forEach { TabButton(state, it, Modifier.fillMaxWidth()) }
        }
        content(Modifier.weight(1f).fillMaxHeight())
    } else Column(inset) {
        content(Modifier.weight(1f).fillMaxWidth())
        Row(rail.fillMaxWidth().background(Raised).horizontalScroll(rememberScrollState())) {
            tabs.filter(state::shows).forEach { TabButton(state, it, Modifier.widthIn(min = 76.dp)) }
        }
    }
}

@Composable
private fun TabButton(state: AppState, tab: Tab, modifier: Modifier) {
    val on = state.tab == tab
    val title = if (tab == Tab.Home) state.library else tab.title
    val icon = if (tab == Tab.Home && state.library == "Plex") R.drawable.plex else tab.icon
    val press = press@{
        if (!on && tab is Tab.Web && openOwnApp(state.activity, tab.site)) return@press
        val before = Triple(state.tab, state.pages.last(), state.network.way.lastOrNull())
        // Pressing it again leads back to its beginning.
        if (on && tab == Tab.Network) state.network.way.clear()
        if (on && tab == Tab.Home) while (state.pages.size > 1) state.back()
        state.tab = tab
        // Pressing the open site again leads into its page.
        if (byRemote && on && tab is Tab.Web) runCatching { state.activity.site(tab.site).web.requestFocus() }
        state.fromMenu = before != Triple(state.tab, state.pages.last(), state.network.way.lastOrNull())
    }
    Column((if (on) modifier.focusRequester(state.menu) else modifier).clickable(onClick = press).padding(horizontal = 6.dp, vertical = 8.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        Box(Modifier.clip(MaterialTheme.shapes.large).background(if (on) Accent.copy(alpha = 0.25f) else Raised).padding(horizontal = 14.dp, vertical = 3.dp)) {
            Glyph(icon, null, tint = if (on) Accent else Faint)
        }
        Text(title, color = if (on) Accent else Faint, style = MaterialTheme.typography.labelSmall, maxLines = 1)
    }
}
