package app.kplayer

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.util.Locale

/** Asks the Rust part for an object; tests answer themselves. */
typealias Ask = suspend (op: String, fields: Array<out Pair<String, Any?>>) -> JSONObject

private val greek = Locale.forLanguageTag("el")

/** ISO 639 also has older names with three letters for some languages, and subtitles use them. */
private val threeLetters: Map<String, String> by lazy {
    Locale.getISOLanguages().associateBy { runCatching { Locale.forLanguageTag(it).isO3Language }.getOrDefault(it) } + mapOf(
        "gre" to "el", "gr" to "el", "ger" to "de", "fre" to "fr", "dut" to "nl", "cze" to "cs", "rum" to "ro", "alb" to "sq", "chi" to "zh",
        "per" to "fa", "slo" to "sk", "ice" to "is", "mac" to "mk", "may" to "ms", "arm" to "hy", "baq" to "eu", "bur" to "my", "geo" to "ka",
        "wel" to "cy", "tib" to "bo", "scc" to "sr", "scr" to "hr", "pob" to "pt-BR", "jp" to "ja", "cn" to "zh", "ua" to "uk",
    )
}

/** What a language is called in Greek; the code itself when it means nothing. */
fun languageName(code: String): String {
    val parts = code.trim().replace('_', '-').split('-', limit = 2)
    val first = parts[0].lowercase()
    if (first in setOf("", "und", "unk", "mis", "zxx")) return ""
    val tag = (threeLetters[first] ?: first) + (parts.getOrNull(1)?.let { "-$it" } ?: "")
    val locale = Locale.forLanguageTag(tag)
    val name = locale.getDisplayName(greek)
    return if (name.isEmpty() || locale.getDisplayLanguage(greek).equals(first, true)) code.uppercase() else name.replaceFirstChar { it.titlecase(greek) }
}

/** Subtitles that someone offers on the internet. `exact`: made for this very file. */
data class SubFound(val provider: String, val id: String, val name: String, val language: String, val exact: Boolean)

class SubsAnswer(val title: String, val found: List<SubFound>, val problems: List<String>)

fun readSubs(o: JSONObject) = SubsAnswer(
    o.optString("title"),
    o.optJSONArray("found").map { SubFound(it.optString("provider"), it.optString("id"), it.optString("name"), it.optString("language"), it.optBoolean("exact")) }
        .filter { it.id.isNotEmpty() },
    o.optJSONArray("problems").texts(),
)

/** The search for subtitles of one video. */
class SubSearch(private val scope: CoroutineScope, private val keys: () -> Pair<String, String>, private val ask: Ask) {
    var title by mutableStateOf("")
        private set
    var busy by mutableStateOf(false)
        private set
    var answer by mutableStateOf<SubsAnswer?>(null)
        private set
    var problem by mutableStateOf<String?>(null)
        private set
    /** The one that is being downloaded. */
    var taking by mutableStateOf<SubFound?>(null)
        private set
    private var name = ""
    private var id: String? = null
    private var typed = false
    private var job: Job? = null

    /** Another video. */
    fun about(name: String, id: String?) {
        job?.cancel()
        busy = false
        taking = null
        answer = null
        problem = null
        typed = false
        this.name = name
        this.id = id
        title = name.replace(Regex("""\.\w{2,4}$"""), "")
    }

    fun type(text: String) {
        title = text
        typed = true
    }

    fun search() {
        if (title.isBlank()) return
        val (first, second) = keys()
        busy = true
        start {
            answer = null
            val got = readSubs(ask("subs_search", arrayOf(
                "name" to if (typed) title.trim() else name, "id" to id, "typed" to typed, "opensubtitles" to first, "subdl" to second,
            )))
            answer = got
            // What the name was understood as, easier to correct.
            if (!typed && got.title.isNotBlank()) title = got.title
        }
    }

    /** `use` gets the file, its language and its name. */
    fun take(sub: SubFound, use: suspend (String, String, String) -> Unit) {
        if (taking != null) return
        val (first, second) = keys()
        taking = sub
        start {
            val got = ask("subs_download", arrayOf("id" to sub.id, "provider" to sub.provider, "opensubtitles" to first, "subdl" to second))
            use(got.getString("file"), got.text("language") ?: sub.language, got.text("name") ?: sub.name)
        }
    }

    private fun start(what: suspend () -> Unit) {
        job?.cancel()
        problem = null
        job = scope.launch {
            try {
                what()
            } catch (e: CancellationException) {
                // Something newer has begun, and it is that one's turn to say how it goes.
                throw e
            } catch (e: Exception) {
                problem = e.message ?: "Κάτι πήγε στραβά."
            }
            busy = false
            taking = null
        }
    }
}
