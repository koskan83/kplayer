package app.kplayer

import java.net.URLEncoder

/** The sites that are shown as they are, inside the app. */
enum class Site(val title: String, val icon: Int, val home: String, val desktop: Boolean) {
    YouTube("YouTube", R.drawable.youtube, "https://m.youtube.com/", false),
    // For phones these four only show the way to their own app.
    Netflix("Netflix", R.drawable.netflix, "https://www.netflix.com/", true),
    Disney("Disney+", R.drawable.disney, "https://www.disneyplus.com/", true),
    Prime("Prime Video", R.drawable.prime, "https://www.primevideo.com/", true),
    Ertflix("ERTFLIX", R.drawable.ertflix, "https://www.ertflix.gr/", true),
    Stremio("Stremio", R.drawable.stremio, "https://web.stremio.com/", false);

    /** The app that a TV opens instead of the page: Netflix does not play in a page there. */
    val tvApp get() = if (this == Netflix) "com.netflix.ninja" else null

    /** Whether it shows what it finds to everyone. The others are searched only with an account. */
    val open get() = this == YouTube || this == Prime || this == Ertflix || this == Stremio

    /** Where it shows whether the user is signed in, without telling it what is searched for. */
    val door get() = if (this == Disney) "https://www.disneyplus.com/browse/home" else home

    /** Scripts for its pages: they type the words of a search, where the site has no address for one, and fit them to touch. */
    val scripts get() = when (this) {
        Disney -> listOf("search_disney.js")
        Ertflix -> listOf("touch_ertflix.js", "search_ertflix.js")
        else -> emptyList()
    }

    /** The page with what the site finds. */
    fun search(term: String): String = when (this) {
        YouTube -> "https://www.youtube.com/results?search_query="
        Netflix -> "https://www.netflix.com/search?q="
        // Read by search_disney.js.
        Disney -> "https://www.disneyplus.com/browse/home?kplayer="
        Prime -> "https://www.primevideo.com/search?phrase="
        // Read by search_ertflix.js.
        Ertflix -> "https://www.ertflix.gr/#/search?kplayer="
        Stremio -> "https://web.stremio.com/#/search?search="
    } + encoded(term)
}

private fun encoded(text: String) = URLEncoder.encode(text, "UTF-8").replace("+", "%20")

/** Whether a page may be shown inside the app. The same rules as `belongs_here` on the desktop. */
fun belongsHere(site: Site, url: String): Boolean {
    if (url.startsWith("about:")) return true
    if (!url.startsWith("https://")) return false
    val rest = url.removePrefix("https://")
    val host = rest.takeWhile { it !in "/?#" }
    val path = rest.drop(host.length).trimStart('/')
    val labels = host.split('.').reversed()
    fun under(vararg names: String) = labels.take(names.size) == names.toList()
    // example.com, example.gr, example.co.uk
    fun anyCountry(name: String) = under("com", name) ||
        labels.size >= 2 && labels[0].length == 2 && labels[1] == name ||
        labels.size >= 3 && labels[0].length == 2 && labels[1] in listOf("com", "co") && labels[2] == name
    return when (site) {
        Site.Netflix -> under("com", "netflix")
        Site.Disney -> under("com", "disneyplus")
        // Signing in happens at Amazon; the shop itself stays out.
        Site.Prime -> under("com", "primevideo") || anyCountry("amazon") && listOf("ap/", "ax/", "gp/video").any(path::startsWith)
        Site.Ertflix -> under("gr", "ertflix")
        Site.Stremio -> host == "web.stremio.com" || host == "app.strem.io"
        // Links in descriptions go through youtube.com/redirect.
        Site.YouTube -> under("com", "youtube") && path != "redirect" && !path.startsWith("redirect?") ||
            host == "youtu.be" || anyCountry("google")
    }
}

private val atHome = Regex("""(localhost|127\.\d+\.\d+\.\d+|10\.\d+\.\d+\.\d+|192\.168\.\d+\.\d+|172\.(1[6-9]|2\d|3[01])\.\d+\.\d+)(:\d+)?""")

/** The video in a link with which Stremio asks Android for a player, if it is one. */
fun videoForPlayer(url: String): String? {
    if (!url.startsWith("intent://")) return null
    val (address, about) = url.removePrefix("intent://").split("#Intent;", limit = 2).takeIf { it.size == 2 } ?: return null
    val fields = about.split(';')
    if (fields.none { it == "type=video" || it.startsWith("type=video/") }) return null
    val host = address.takeWhile { it !in "/?#" }
    if (host.isEmpty()) return null
    // It always says https, also about the program of Stremio at home, which answers without it.
    val scheme = if ("scheme=http" in fields || atHome.matches(host)) "http" else "https"
    return "$scheme://$address"
}

/** The way browsers introduce themselves when asked for the desktop version of a page. */
fun desktopAgent(agent: String) = agent
    .replace(Regex("""\(Linux; Android [^)]*\)"""), "(X11; Linux x86_64)")
    .replace(" Version/4.0", "")
    .replace(" Mobile ", " ")
