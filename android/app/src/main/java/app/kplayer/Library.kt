package app.kplayer

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import org.json.JSONArray

/** A page of the library. */
sealed interface Place {
    data object Home : Place
    data class Of(val id: String, val title: String) : Place
    data class Search(val term: String) : Place
}

/** What has been loaded, kept while other pages are open. */
class Shown(val place: Place) {
    var page by mutableStateOf<Page?>(null)
    var problem by mutableStateOf<Problem?>(null)
    /** Asks everywhere at once; only for a search. */
    var search: Search? = null
    val trail = Trail()
}

@Composable
fun Library(app: AppState) {
    val shown = app.pages.last()
    // Pages below the open one keep how far they were scrolled.
    val kept = rememberSaveableStateHolder()
    kept.SaveableStateProvider("${app.pages.size} ${shown.place}") {
        CompositionLocalProvider(LocalTrail provides shown.trail) { LibraryPage(app, shown) }
    }
}

@Composable
private fun LibraryPage(app: AppState, shown: Shown) {
    (shown.place as? Place.Search)?.let { place ->
        val search = remember(shown) { shown.search ?: Search(app, place.term).also { shown.search = it } }
        Column(Modifier.fillMaxSize()) {
            Heading(app, place)
            key(shown) { SearchView(app, search) }
        }
        return
    }
    LaunchedEffect(shown, app.fresh, app.lock.open) {
        shown.problem = null
        try {
            app.restored.await()
            val answer = when (val place = shown.place) {
                Place.Home -> Core.askObject("page", "place" to "home", "hidden" to JSONArray(app.outLibraries))
                is Place.Search -> return@LaunchedEffect
                is Place.Of -> Core.askObject("page", "place" to "item", "id" to place.id)
            }
            shown.page = readPage(answer)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            shown.problem = e as? Problem ?: Problem("Κάτι πήγε στραβά: ${e.message}")
            if (shown.problem?.signedOut == true) app.forgetJellyfin()
        }
    }
    Column(Modifier.fillMaxSize()) {
        Heading(app, shown.place)
        val (page, problem) = shown.page to shown.problem
        when {
            !app.signedIn -> Notice(
                "Σύνδεσε το Jellyfin ή το Plex για να δεις τη βιβλιοθήκη σου εδώ.\nΤα βίντεο ${Gadget.here.of}, οι σελίδες και η αναζήτηση δουλεύουν και χωρίς αυτά.",
                "Σύνδεση",
            ) { app.tab = Tab.Settings }
            page == null && problem == null -> Busy()
            page == null -> Notice(problem!!.message!!, "Ξανά") { app.retry() }
            page.top == null && page.sections.isEmpty() && app.notice != null -> Notice(app.notice!!, "Ξανά") { app.retry() }
            page.top == null && page.sections.isEmpty() && page.views.isEmpty() -> Notice("Δεν υπάρχει τίποτα εδώ.")
            else -> key(shown) { PageView(app, if (shown.place == Place.Home) withoutParts(page, app.switchedOff) else page, listOfNotNull(problem?.message, page.problem, app.notice).distinct()) }
        }
    }
}

@Composable
private fun Heading(app: AppState, place: Place) {
    var term by remember(place) { mutableStateOf((place as? Place.Search)?.term ?: "") }
    val keyboard = LocalSoftwareKeyboardController.current
    if (place == Place.Home) {
        Text(app.library, Modifier.padding(start = 16.dp, top = 8.dp), style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
        HiddenButton(hiddenThings(app), app.lock, Modifier.padding(horizontal = 16.dp))
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (app.pages.size > 1) IconButton({ app.back() }) { Glyph(R.drawable.back, "Πίσω") }
        if (place is Place.Of) {
            Text(place.title, Modifier.weight(1f).padding(start = 4.dp), style = MaterialTheme.typography.titleLarge)
            if (app.pages.first().page?.views.orEmpty().any { it.id == place.id }) {
                HideButton(app.lock, place.id in app.hiddenLibraries) { app.back(); app.toggleLibrary(place.id) }
            }
        } else {
            Typing(Modifier.fillMaxWidth()) { place -> OutlinedTextField(
                term, { term = it }, place.fillMaxWidth(), singleLine = true, shape = MaterialTheme.shapes.extraLarge,
                placeholder = { Text("Αναζήτηση παντού") },
                leadingIcon = { Glyph(R.drawable.search, null, tint = Faint) },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = {
                    keyboard?.hide()
                    if (term.isNotBlank()) app.search(term.trim())
                }),
            ) }
        }
    }
}

@Composable
private fun PageView(app: AppState, page: Page, problems: List<String>) {
    val all: (LazyGridItemSpanScopeAll) = { GridItemSpan(maxLineSpan) }
    // Whole folders are here with everything they have.
    val folder = page.sections.any { it.grid && it.items.size >= 8 }
    var order by rememberSaveable { mutableStateOf(Order.Server) }
    var unseen by rememberSaveable { mutableStateOf(false) }
    LazyVerticalGrid(
        GridCells.Adaptive(112.dp), Modifier.fillMaxSize(), rememberLazyGridState(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        for (text in problems) item(span = all) { Text(text, color = Color(0xFFFFB4A9)) }
        page.top?.let { top -> item(span = all) { TopView(app, top) } }
        if (page.views.isNotEmpty()) item(span = all) {
            LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(page.views.filter { it.id !in app.outLibraries }, { it.id }) { view -> AssistChip({ app.open(view) }, { Text(view.title) }) }
            }
        }
        if (folder) item(span = all) {
            LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                item { FilterChip(unseen, { unseen = !unseen }, { Text("Δεν τα έχω δει") }) }
                items(Order.entries) { FilterChip(order == it, { order = it }, { Text(it.title) }) }
            }
        }
        for (section in page.sections) {
            if (section.title.isNotEmpty()) item(span = all) {
                Text(section.title, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            }
            if (section.grid) items(if (folder) arranged(section.items, order, unseen) else section.items, { it.id }) { ItemCard(app, it, false, Modifier.remembered("${section.title} ${it.id}")) }
            else item(span = all) {
                val width = if (section.wide) 208.dp else 116.dp
                val room = roomFor(section.items.map { textsOf(it, section.wide) }, width)
                LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    items(section.items) { ItemCard(app, it, section.wide, Modifier.remembered("${section.title} ${it.id}").width(width), room) }
                }
            }
        }
    }
}

private typealias LazyGridItemSpanScopeAll = androidx.compose.foundation.lazy.grid.LazyGridItemSpanScope.() -> GridItemSpan

/** What is written below the picture of something from a server. */
fun textsOf(item: Item, wide: Boolean): Pair<String, String> {
    val title = if (wide && item.series != null) item.series else item.title
    val about = if (wide && item.series != null) listOf(item.about, item.title).filter { it.isNotEmpty() }.joinToString(" · ") else item.about
    val seen = if (item.played) "✓ " else ""
    return title to seen + about
}

@Composable
fun ItemCard(app: AppState, item: Item, wide: Boolean, modifier: Modifier, room: Dp = 0.dp) {
    val (title, about) = textsOf(item, wide)
    Card(title, about, wide, item.progress, modifier, { app.choose(item, wide) }, room) { place ->
        ServerPicture(item, wide && !item.image, if (wide) 480 else 320, place, title)
    }
}

@Composable
private fun TopView(app: AppState, top: Top) {
    Box(Modifier.fillMaxWidth().heightIn(min = 220.dp).clip(MaterialTheme.shapes.large)) {
        ServerPicture(top.item, true, 1280, Modifier.matchParentSize())
        Box(Modifier.matchParentSize().background(Brush.verticalGradient(listOf(Color(0x330E1015), Color(0xF20E1015)))))
        Column(Modifier.align(Alignment.BottomStart).padding(16.dp), Arrangement.spacedBy(8.dp)) {
            top.why?.let { Text(it, color = Accent, style = MaterialTheme.typography.labelLarge) }
            Text(top.item.series ?: top.item.title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
            val line = listOfNotNull(
                top.item.title.takeIf { top.item.series != null }, top.item.about.ifEmpty { null },
                top.item.duration.takeIf { it >= 60 }?.let { "${(it / 60).toInt()} λεπτά" },
            )
            if (line.isNotEmpty()) Text(line.joinToString(" · "), color = Faint)
            top.item.overview?.let {
                Text(it, maxLines = if (top.why == null) 12 else 3, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                top.play?.let { play -> Button({ app.play(play.item) }, Modifier.remembered("play", app.pages.size > 1)) { Text(play.text) } }
                top.more?.let { id -> OutlinedButton({ app.open(id, top.item.series ?: top.item.title) }) { Text("Περισσότερα") } }
            }
        }
    }
}
