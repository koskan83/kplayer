package app.kplayer

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

/** Something that was hidden, how to look into it, and how to bring it back. */
class Hidden(val name: String, val open: () -> Unit, val show: () -> Unit)

/** Folders of the device and libraries together, so that there is one place to look for them. */
fun hiddenThings(app: AppState): List<Hidden> {
    val known = app.pages.first().page?.views.orEmpty().associate { it.id to it.title }
    return app.hiddenLibraries.map { id ->
        val name = known[id] ?: "Βιβλιοθήκη ενός server"
        Hidden(name, { app.tab = Tab.Home; app.open(id, name) }) { app.toggleLibrary(id) }
    } + app.hiddenFolders.sortedWith(::naturalOrder).map { name ->
        // There they come first.
        if (name.startsWith("smb://")) Hidden("${netName(name)} (δίκτυο)", { app.tab = Tab.Network }) { app.toggleFolder(name) }
        else Hidden("${folderTitle(name)} (συσκευή)", { app.tab = Tab.Device }) { app.toggleFolder(name) }
    }
}

private enum class Step { None, Pin, List, NewPin }

/** Only there when something is hidden. What it is can be seen after the number of the user. */
@Composable
fun HiddenButton(things: List<Hidden>, lock: Lock, modifier: Modifier = Modifier) {
    var step by remember { mutableStateOf(Step.None) }
    if (things.isNotEmpty()) Row(modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        FilledTonalButton({ step = if (lock.open) Step.List else Step.Pin }) { Text("Κρυμμένοι φάκελοι (${things.size})") }
        if (lock.open) TextButton({ lock.close() }) { Text("Κλείδωμα") }
    }
    when (step) {
        Step.None -> {}
        Step.Pin -> {
            // Until now there was no number.
            val first = remember { !lock.chosen }
            PinDialog(lock, first, { step = Step.None }) {
                if (first) lock.openNow()
                step = Step.List
            }
        }
        Step.NewPin -> PinDialog(lock, true, { step = Step.List }) { step = Step.List }
        Step.List -> if (lock.open && things.isNotEmpty()) AlertDialog(
            onDismissRequest = { step = Step.None },
            title = { Text("Κρυμμένοι φάκελοι") },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                    Text("Τώρα φαίνονται στη θέση τους. Κλειδώνουν ξανά μόλις φύγεις από το kplayer.", color = Faint)
                    for (thing in things) Column {
                        Text(thing.name, style = MaterialTheme.typography.titleMedium)
                        Row {
                            TextButton({ step = Step.None; thing.open() }) { Text("Άνοιγμα") }
                            TextButton(thing.show) { Text("Εμφάνιση σε όλους") }
                        }
                    }
                    TextButton({ step = Step.NewPin }) { Text("Αλλαγή PIN") }
                }
            },
            confirmButton = { TextButton({ step = Step.None }) { Text("Κλείσιμο") } },
        )
    }
    // Otherwise the list would open by itself the next time.
    LaunchedEffect(things.isEmpty(), lock.open) {
        if (things.isEmpty() || !lock.open && (step == Step.List || step == Step.NewPin)) step = Step.None
    }
}
