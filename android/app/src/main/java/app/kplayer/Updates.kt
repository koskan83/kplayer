package app.kplayer

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.os.SystemClock
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.File

private const val DAY = 24 * 60 * 60 * 1000L

/** A newer version of the app: looked for on GitHub and downloaded. Android itself asks before it installs it. */
class Updates(
    private val scope: CoroutineScope,
    private val ask: suspend (String, Array<out Pair<String, Any?>>) -> Any?,
    /** The connection costs by the megabyte. */
    private val costly: () -> Boolean,
) {
    sealed interface State {
        data object Unknown : State
        data object Looking : State
        data object Newest : State
        data class Found(val version: String, val megabytes: Long) : State
        data class Fetching(val version: String, val share: Float) : State
        data class Ready(val version: String, val file: String) : State
        data class Failed(val why: String) : State
    }

    var state by mutableStateOf<State>(State.Unknown)
        private set
    /** The user has put it off, until the app begins again. */
    var later by mutableStateOf(false)
    private var looked: Long? = null

    /** At most once a day; a download that has ended stays as it is. */
    fun lookByItself(now: Long = SystemClock.elapsedRealtime()) {
        if (looked?.let { now - it < DAY } == true || state is State.Ready) return
        look(now)
    }

    fun look(now: Long = SystemClock.elapsedRealtime()) = work {
        looked = now
        state = State.Looking
        val found = ask("update_look", arrayOf("version" to BuildVersion.name)) as? JSONObject
        if (found == null) {
            state = State.Newest
            return@work
        }
        val version = found.getString("version")
        state = State.Found(version, (found.optLong("size") + 999_999) / 1_000_000)
        if (!costly()) download(version)
    }

    fun fetch() {
        val version = (state as? State.Found)?.version ?: return
        work { download(version) }
    }

    private suspend fun download(version: String) {
        state = State.Fetching(version, 0f)
        val progress = scope.launch {
            while (true) {
                delay(500)
                val share = runCatching { ask("update_progress", emptyArray()) as Number }.getOrNull() ?: continue
                if (state is State.Fetching) state = State.Fetching(version, share.toFloat())
            }
        }
        try {
            state = State.Ready(version, ask("update_fetch", emptyArray()) as String)
        } finally {
            progress.cancel()
        }
    }

    private fun work(what: suspend () -> Unit) {
        if (state is State.Looking || state is State.Fetching) return
        // At once, so that a second press does not begin another.
        state = State.Looking
        scope.launch {
            try {
                what()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                state = State.Failed(e.message ?: "Κάτι πήγε στραβά.")
            }
        }
    }
}

fun costlyConnection(context: Context) = context.getSystemService(ConnectivityManager::class.java)?.isActiveNetworkMetered != false

/** Android asks the user, the first time also whether kplayer may bring apps at all. */
fun installer(context: Context, file: File): Intent = Intent(Intent.ACTION_VIEW)
    .setDataAndType(FileProvider.getUriForFile(context, "${context.packageName}.updates", file), "application/vnd.android.package-archive")
    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)

/** The button for what can be done now, if anything. */
@Composable
private fun NextStep(updates: Updates, install: (String) -> Unit) = when (val now = updates.state) {
    is Updates.State.Ready -> Button({ install(now.file) }) { Text("Εγκατάσταση") }
    is Updates.State.Found -> Button(updates::fetch) { Text("Λήψη (${now.megabytes} MB)") }
    else -> {}
}

/** A line above the first page, only when there is something for the user to decide. */
@Composable
fun UpdateLine(updates: Updates, install: (String) -> Unit) {
    val version = when (val now = updates.state) {
        is Updates.State.Ready -> now.version
        is Updates.State.Found -> now.version
        else -> return
    }
    if (updates.later) return
    Surface(color = Raised) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Text("Νέα έκδοση: kplayer $version", Modifier.weight(1f))
            NextStep(updates, install)
            TextButton({ updates.later = true }) { Text("Αργότερα") }
        }
    }
}

@Composable
fun ColumnScope.UpdateSettings(updates: Updates, on: Boolean, switch: (Boolean) -> Unit, install: (String) -> Unit) {
    val now = updates.state
    val text = when (now) {
        Updates.State.Unknown -> null
        Updates.State.Looking -> "Έλεγχος…"
        Updates.State.Newest -> "Έχεις την τελευταία έκδοση."
        is Updates.State.Found -> "Υπάρχει η έκδοση ${now.version}."
        is Updates.State.Fetching -> "Κατεβαίνει η έκδοση ${now.version}: ${(now.share * 100).toInt()}%"
        is Updates.State.Ready -> "Η έκδοση ${now.version} κατέβηκε και είναι έτοιμη."
        is Updates.State.Failed -> "Δεν έγινε: ${now.why}"
    }
    Text("Έχεις την ${BuildVersion.name}. Ο έλεγχος και η λήψη γίνονται από το GitHub.", color = Faint)
    if (text != null) Text(text)
    NextStep(updates, install)
    if (now is Updates.State.Unknown || now is Updates.State.Newest || now is Updates.State.Failed) {
        OutlinedButton({ updates.look() }) { Text("Έλεγχος τώρα") }
    }
    Switched("Αυτόματα, μία φορά τη μέρα (λήψη μόνο με Wi-Fi)", on, switch)
}
