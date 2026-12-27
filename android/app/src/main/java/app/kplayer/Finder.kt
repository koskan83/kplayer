package app.kplayer

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject

/** Something that a site has found. */
data class Found(val title: String, val about: String, val url: String, val image: String?)

/** The user has to sign in to the site first. */
class SignedOut : Exception()

private const val FIND_WITHIN = 25_000L
private const val MOST = 30

fun script(context: Context, name: String) = context.assets.open(name).bufferedReader().use { it.readText() }

/** Runs a script in the pages of a site before anything of their own. */
fun atStart(view: WebView, site: Site, script: String) {
    if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
        WebViewCompat.addDocumentStartJavaScript(view, script, origins(site))
    }
}

private fun origins(site: Site) = setOf(site.door, site.search("")).map { "https://" + it.removePrefix("https://").substringBefore('/') }.toSet()

/** What a page says it has found. It is only believed about its own site. */
fun readFound(site: Site, text: String): List<Found>? {
    val items = runCatching { JSONObject(text).getJSONArray("items") }.getOrNull() ?: return null
    return (0 until items.length()).mapNotNull(items::optJSONObject).mapNotNull { o ->
        val url = o.optString("url")
        if (!url.startsWith("https://") || !belongsHere(site, url)) return@mapNotNull null
        Found(o.optString("title").trim(), o.text("about") ?: "", url, o.text("image")?.takeIf { it.startsWith("https://") })
    }.take(MOST)
}

/** Searches a site the way the user would, on a page behind the app. Call it on the main thread. */
@SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
suspend fun findOnSite(activity: MainActivity, site: Site, term: String): List<Found> {
    val needed = listOf(WebViewFeature.DOCUMENT_START_SCRIPT, WebViewFeature.WEB_MESSAGE_LISTENER)
    if (!needed.all(WebViewFeature::isFeatureSupported)) throw Problem("χρειάζεται νεότερο Android System WebView, από το Play Store")
    val store = (activity.application as KPlayer).store
    val answer = CompletableDeferred<List<Found>>()
    // A site that needs an account first says whether there is one, before it is told the words.
    var asking = site.open || store.signedInTo(site)
    val view = WebView(activity)
    try {
        view.settings.run {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            // The script knows the pages for computers.
            userAgentString = desktopAgent(WebSettings.getDefaultUserAgent(activity))
            useWideViewPort = true
        }
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, true)
        if (WebViewFeature.isFeatureSupported(WebViewFeature.MUTE_AUDIO)) WebViewCompat.setAudioMuted(view, true)
        WebViewCompat.addWebMessageListener(view, "kplayer", origins(site)) { _, message, _, mainFrame, _ ->
            if (!mainFrame) return@addWebMessageListener
            when (val said = message.data ?: "") {
                "in" -> {
                    store.noteSignedIn(site, true)
                    if (!asking) {
                        asking = true
                        view.loadUrl(site.search(term))
                    }
                }
                "out" -> if (!site.open) {
                    store.noteSignedIn(site, false)
                    answer.completeExceptionally(SignedOut())
                }
                else -> readFound(site, said)?.let(answer::complete)
            }
        }
        atStart(view, site, "window.ipc = { postMessage: (text) => kplayer.postMessage(text) };")
        site.searchScript?.let { atStart(view, site, script(activity, it)) }
        atStart(view, site, "(${script(activity, "sites.js").trim().trimEnd(';')})(true, ${site.open});")
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) =
                request.isForMainFrame && !belongsHere(site, request.url.toString())

            override fun onPageStarted(view: WebView, url: String, icon: Bitmap?) {
                // Only the user can answer this question.
                if (url.startsWith("https://consent.")) {
                    answer.completeExceptionally(Problem("άνοιξε πρώτα μία φορά τη σελίδα του και απάντησε για τα cookies"))
                }
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) answer.completeExceptionally(Problem("η σελίδα δεν άνοιξε (${error.description})"))
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                answer.completeExceptionally(Problem("δεν έφτασε η μνήμη ${Gadget.here.of}"))
                return true
            }
        }
        // Behind everything instead of hidden: hidden pages do not finish drawing themselves.
        val scale = activity.resources.displayMetrics.density
        val behind = activity.findViewById<ViewGroup>(android.R.id.content)
        behind.addView(view, 0, FrameLayout.LayoutParams((1000 * scale).toInt(), (900 * scale).toInt()))
        view.loadUrl(if (asking) site.search(term) else site.door)
        return withTimeoutOrNull(FIND_WITHIN) { answer.await() } ?: throw Problem("δεν ήρθαν αποτελέσματα")
    } finally {
        (view.parent as? ViewGroup)?.removeView(view)
        view.stopLoading()
        view.destroy()
    }
}
