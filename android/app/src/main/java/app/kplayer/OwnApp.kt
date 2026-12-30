package app.kplayer

import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri

private val netflixTitle = Regex("""https://www\.netflix\.com/(?:[a-z-]+/)?(title|watch)/(\d+).*""")

/** What to try, in order, for showing an address of a site in the site's own app. The last is the shop, if the app is missing. */
fun ownAppIntents(context: Context, site: Site, url: String): List<Intent> {
    val name = site.tvApp ?: return emptyList()
    val packages = context.packageManager
    val start = packages.getLeanbackLaunchIntentForPackage(name) ?: packages.getLaunchIntentForPackage(name)
    if (start == null) return listOf(Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=$name")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    // Not documented by Netflix. It wants the extra as text, and a fresh start, or it stays where it was.
    val title = netflixTitle.matchEntire(url)?.let {
        Intent(Intent.ACTION_VIEW, Uri.parse("http://www.netflix.com/${it.groupValues[1]}/${it.groupValues[2]}"))
            .setComponent(ComponentName(name, "$name.MainActivity"))
            .putExtra("source", "30")
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
    }
    return listOfNotNull(title, start)
}

/** On a TV, opens the site's own app where its page does not play. False if the page has to do. */
fun openOwnApp(context: Context, site: Site, url: String = site.home): Boolean {
    if (Gadget.here != Gadget.Tv) return false
    return ownAppIntents(context, site, url).any {
        try {
            context.startActivity(it)
            true
        } catch (_: ActivityNotFoundException) {
            false
        } catch (_: SecurityException) {
            false
        }
    }
}
