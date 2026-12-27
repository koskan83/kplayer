package app.kplayer

import org.json.JSONArray
import org.json.JSONObject

data class Item(
    val id: String,
    val title: String,
    val series: String?,
    val full: String,
    val about: String,
    val playable: Boolean,
    val progress: Float,
    val played: Boolean,
    val overview: String?,
    val duration: Double,
    val image: Boolean,
    val backdrop: Boolean,
    val year: Int? = null,
)

data class Play(val item: Item, val text: String)

data class Top(val item: Item, val play: Play?, val why: String?, val more: String?)

data class Section(val title: String, val wide: Boolean, val grid: Boolean, val items: List<Item>)

data class Page(val top: Top?, val sections: List<Section>, val views: List<Item>, val problem: String?)

fun JSONObject.text(name: String): String? = if (isNull(name)) null else optString(name).ifEmpty { null }

fun <T> JSONArray?.map(make: (JSONObject) -> T): List<T> =
    if (this == null) emptyList() else (0 until length()).map { make(getJSONObject(it)) }

fun JSONArray?.texts(): List<String> =
    if (this == null) emptyList() else (0 until length()).map { optString(it) }.filter { it.isNotBlank() }

fun readItem(o: JSONObject) = Item(
    id = o.getString("id"),
    title = o.optString("title"),
    series = o.text("series"),
    full = o.optString("full"),
    about = o.optString("about"),
    playable = o.optBoolean("playable"),
    progress = o.optDouble("progress", 0.0).toFloat(),
    played = o.optBoolean("played"),
    overview = o.text("overview"),
    duration = o.optDouble("duration", 0.0),
    image = o.optBoolean("image"),
    backdrop = o.optBoolean("backdrop"),
    year = o.optInt("year").takeIf { it > 0 },
)

private fun readPlay(o: JSONObject) = Play(readItem(o.getJSONObject("item")), o.getString("text"))

fun readPage(o: JSONObject) = Page(
    top = o.optJSONObject("top")?.let { t ->
        Top(readItem(t.getJSONObject("item")), t.optJSONObject("play")?.let(::readPlay), t.text("why"), t.text("more"))
    },
    sections = o.optJSONArray("sections").map { s ->
        Section(s.optString("title"), s.optBoolean("wide"), s.optBoolean("grid"), s.optJSONArray("items").map(::readItem))
    },
    views = o.optJSONArray("views").map(::readItem),
    problem = o.text("problem"),
)

/** What the first page of the library is made of. The titles are those of `home` in pages.rs. */
enum class Part(val title: String, val has: (Section) -> Boolean) {
    Top("Πρόταση στην κορυφή", { false }),
    Resume("Συνέχισε να βλέπεις", { it.title == "Συνέχισε να βλέπεις" }),
    Next("Επόμενα επεισόδια", { it.title == "Επόμενα επεισόδια" }),
    News("Νέα στις βιβλιοθήκες", { it.title.startsWith("Νέα: ") }),
}

/** The first page without what the user has switched off. */
fun withoutParts(page: Page, off: Set<String>): Page {
    val out = Part.entries.filter { it.name in off }
    return page.copy(top = page.top.takeIf { Part.Top !in out }, sections = page.sections.filter { s -> out.none { it.has(s) } })
}

enum class Order(val title: String) { Server("Σειρά του server"), Name("Όνομα"), Newest("Νεότερα πρώτα") }

/** The same things in another order, or only those that have not been seen. */
fun arranged(items: List<Item>, order: Order, unseen: Boolean): List<Item> {
    val left = if (unseen) items.filter { !it.played } else items
    return when (order) {
        Order.Server -> left
        Order.Name -> left.sortedWith { a, b -> naturalOrder(plain(a.title), plain(b.title)) }
        Order.Newest -> left.sortedByDescending { it.year ?: 0 }
    }
}

fun clock(seconds: Double): String {
    val s = seconds.coerceAtLeast(0.0).toLong()
    return if (s < 3600) "%d:%02d".format(s / 60, s % 60) else "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60)
}
