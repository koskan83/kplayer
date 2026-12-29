package app.kplayer

import android.annotation.SuppressLint
import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.view.View
import android.view.KeyEvent
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.*
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/** One of the sites. It stays open, where the user left it, until the app is closed. */
@SuppressLint("SetJavaScriptEnabled")
class SitePage(private val activity: MainActivity, val site: Site, start: String = site.home) {
    private val store = (activity.application as KPlayer).store
    var progress by mutableIntStateOf(0)
    var canGoBack by mutableStateOf(false)
    var problem by mutableStateOf<String?>(null)
    /** A link that leads out of the site. */
    var outside by mutableStateOf<String?>(null)
    var desktop by mutableStateOf(store.desktopPage(site))
        private set
    private var full: View? = null
    private var leaveFull: WebChromeClient.CustomViewCallback? = null
    private val normalAgent = WebSettings.getDefaultUserAgent(activity)

    val view = WebView(activity).apply {
        // Otherwise it wraps its content, and tells the page that the screen has no height: Stremio, which
        // fills exactly the screen, stays empty.
        layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        setBackgroundColor(Color.rgb(14, 16, 21))
        settings.javaScriptEnabled = true
        settings.domStorageEnabled = true
        settings.mediaPlaybackRequiresUserGesture = false
        settings.setSupportMultipleWindows(false)
        settings.allowFileAccess = false
        settings.allowContentAccess = false
        // The program of Stremio, on a computer at home, answers without https.
        if (site == Site.Stremio) settings.mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
        CookieManager.getInstance().setAcceptThirdPartyCookies(this, true)
        webViewClient = Pages()
        webChromeClient = Chrome()
    }

    init {
        introduce()
        site.scripts.forEach { atStart(view, site, script(activity, it)) }
        view.loadUrl(start)
    }

    fun open(url: String) = view.loadUrl(url)

    private fun introduce() = view.settings.run {
        userAgentString = if (desktop) desktopAgent(normalAgent) else normalAgent
        useWideViewPort = desktop
        loadWithOverviewMode = desktop
        setSupportZoom(desktop)
        builtInZoomControls = desktop
        displayZoomControls = false
    }

    fun switchDesktop() {
        desktop = !desktop
        store.setDesktopPage(site, desktop)
        introduce()
        view.loadUrl(site.home)
    }

    /** What nobody sees should not go on playing. */
    fun rest() {
        view.evaluateJavascript("document.querySelectorAll('video').forEach(v => v.pause())", null)
        view.onPause()
    }

    fun wake() = view.onResume()

    /** The buttons above the page. */
    val bar = FocusRequester()
    /** The page itself. */
    val web = FocusRequester()
    /** The arrows are for the page, and not for the buttons around it. */
    var focused = false
    val pointed get() = focused || fills
    /** A video has the whole screen. */
    val fills get() = full != null
    /** What is touched now. */
    val surface: View get() = full ?: view

    /** The menu gets the arrows. */
    fun leave() {
        if (full != null) leaveFull?.onCustomViewHidden()
        focused = false
        view.clearFocus()
    }

    /** With a video on the whole screen, and no pointer: arrows go back and forward, OK pauses. */
    fun playerKey(event: KeyEvent): Boolean {
        val what = when (event.keyCode) {
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE -> "v.paused ? v.play() : v.pause()"
            KeyEvent.KEYCODE_DPAD_LEFT -> "v.currentTime -= 10"
            KeyEvent.KEYCODE_DPAD_RIGHT -> "v.currentTime += 10"
            // These bring the pointer.
            else -> return false
        }
        // The player of Netflix stops with an error if anyone else moves its video, but it knows the arrows.
        if (site == Site.Netflix && "currentTime" in what) return view.dispatchKeyEvent(event).let { true }
        if (event.action == KeyEvent.ACTION_DOWN) view.evaluateJavascript(
            "(() => { const all = [...document.querySelectorAll('video')]; const v = all.find(v => !v.paused) || all.find(v => v.readyState > 1); if (v) { $what } })()", null,
        )
        return true
    }

    /** Asks the page itself: many scroll something inside them. */
    fun whenAtTop(at: Pair<Float, Float>, then: () -> Unit) = view.evaluateJavascript(
        "(() => { if (scrollY > 0) return false; for (let e = document.elementFromPoint(innerWidth * ${at.first}, innerHeight * ${at.second}); e; e = e.parentElement) " +
            "if (e.scrollTop > 0) return false; return true })()",
    ) { if (it == "true") then() }

    /** Whether there was something to go back from. */
    fun back(): Boolean {
        if (full != null) leaveFull?.onCustomViewHidden()
        else if (view.canGoBack()) view.goBack()
        else return false
        return true
    }

    private inner class Pages : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val url = request.url.toString()
            if (!request.isForMainFrame || belongsHere(site, url)) return false
            if (site == Site.Stremio && request.hasGesture()) videoForPlayer(url)?.let {
                activity.play(Watch.Stream(it))
                return true
            }
            // Addresses of other apps (intent:, market:, nflx:) lead nowhere: everything stays in one place.
            if (request.hasGesture() && request.url.scheme in listOf("https", "http")) outside = url
            return true
        }

        override fun onPageStarted(view: WebView, url: String, icon: Bitmap?) {
            problem = null
        }

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            canGoBack = view.canGoBack()
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame) problem = "Η σελίδα δεν άνοιξε: ${error.description}"
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            // Android has taken its memory back.
            activity.closeSite(site)
            return true
        }
    }

    private inner class Chrome : WebChromeClient() {
        override fun onProgressChanged(view: WebView, percent: Int) {
            progress = percent
        }

        /** Playing protected video, and nothing else such as camera or microphone. */
        override fun onPermissionRequest(request: PermissionRequest) {
            val video = arrayOf(PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID)
            if (belongsHere(site, request.origin.toString()) && video[0] in request.resources) request.grant(video) else request.deny()
        }

        override fun onShowCustomView(view: View, callback: CustomViewCallback) {
            if (full != null) return callback.onCustomViewHidden()
            full = view
            leaveFull = callback
            view.setBackgroundColor(Color.BLACK)
            (activity.window.decorView as ViewGroup).addView(view, FrameLayout.LayoutParams(-1, -1))
            activity.immerse(true)
        }

        override fun onHideCustomView() {
            full?.let { (it.parent as? ViewGroup)?.removeView(it) }
            full = null
            leaveFull = null
            activity.immerse(false)
        }
    }
}

/** The whole screen for a video, sideways. */
fun MainActivity.immerse(on: Boolean) {
    requestedOrientation = if (on) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    val keep = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
    if (on) window.addFlags(keep) else window.clearFlags(keep)
    WindowCompat.getInsetsController(window, window.decorView).run {
        systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (on) hide(WindowInsetsCompat.Type.systemBars()) else show(WindowInsetsCompat.Type.systemBars())
    }
}

@Composable
fun SiteView(page: SitePage, inside: Boolean, leave: () -> Unit) {
    BackHandler(inside || !byRemote) { if (!page.back()) leave() }
    DisposableEffect(page) {
        page.wake()
        onDispose {
            page.focused = false
            page.rest()
        }
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.focusRequester(page.bar).onFocusChanged { if (it.hasFocus) page.focused = false }.focusGroup().fillMaxWidth().height(44.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton({ page.view.goBack() }, enabled = page.canGoBack) { Glyph(R.drawable.back, "Πίσω", tint = LocalContentColor.current) }
            IconButton({ page.view.loadUrl(page.site.home) }) { Glyph(page.site.icon, "Αρχή του ${page.site.title}") }
            Text(page.site.title, Modifier.weight(1f).padding(start = 4.dp), style = MaterialTheme.typography.titleMedium)
            if (byRemote) Text("Κράτα το Πίσω για το μενού", Modifier.padding(end = 8.dp), color = Faint, style = MaterialTheme.typography.bodySmall)
            if (page.site.desktop) FilterChip(page.desktop, { page.switchDesktop() }, { Text("Μορφή υπολογιστή") })
            IconButton({ page.view.reload() }) { Glyph(R.drawable.reload, "Ανανέωση") }
        }
        if (page.progress in 1..99) LinearProgressIndicator({ page.progress / 100f }, Modifier.fillMaxWidth().height(2.dp))
        page.problem?.let { problem ->
            Notice(problem, "Ξανά") {
                page.problem = null
                page.view.reload()
            }
        }
        key(page) {
            val web = @Composable { AndroidView({ page.view.also { (it.parent as? ViewGroup)?.removeView(it) } }, Modifier.fillMaxSize()) }
            if (byRemote) Box(Modifier.fillMaxSize().focusRequester(page.web).onFocusChanged { if (it.hasFocus) page.focused = true }.focusable()) { web() } else web()
        }
    }
    page.outside?.let { url ->
        val context = page.view.context
        AlertDialog(
            onDismissRequest = { page.outside = null },
            title = { Text("Άνοιγμα στον browser;") },
            text = { Text("Ο σύνδεσμος βγάζει έξω από το ${page.site.title}:\n\n${Uri.parse(url).host}") },
            confirmButton = {
                TextButton({
                    page.outside = null
                    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE)) }
                }) { Text("Άνοιγμα") }
            },
            dismissButton = { TextButton({ page.outside = null }) { Text("Μείνε εδώ") } },
        )
    }
}
