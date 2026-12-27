package app.kplayer

import org.junit.Assert.*
import org.junit.Test

class RulesTest {
    @Test fun sitesKeepToThemselves() {
        fun here(site: Site, vararg urls: String) = urls.forEach { assertTrue(it, belongsHere(site, it)) }
        fun away(site: Site, vararg urls: String) = urls.forEach { assertFalse(it, belongsHere(site, it)) }
        here(
            Site.YouTube, "https://m.youtube.com/watch?v=a", "https://youtube.com", "https://accounts.google.com/v3/signin?x=1",
            "https://accounts.google.gr/x", "https://consent.google.co.uk/x", "about:blank",
        )
        away(
            Site.YouTube, "https://www.youtube.com/redirect?q=https%3A%2F%2Fexample.com", "https://google.evil.com/",
            "https://youtube.com.evil.example/", "https://notyoutube.com/", "https://user@evil.example/youtube.com",
            "http://www.youtube.com/", "file:///sdcard/x", "intent://www.youtube.com/#Intent;end", "vnd.youtube:abc",
        )
        here(Site.Netflix, "https://www.netflix.com/gr-en/login", "https://netflix.com")
        away(Site.Netflix, "https://netflix.com.evil.example/", "nflx://www.netflix.com/", "market://details?id=com.netflix.mediaclient")
        here(Site.Disney, "https://www.disneyplus.com/identity/login")
        here(
            Site.Prime, "https://www.primevideo.com/detail/0Q", "https://eu.primevideo.com/auth/return?_t=1",
            "https://www.amazon.co.uk/ap/signin?openid.mode=x", "https://www.amazon.com/ap/mfa", "https://www.amazon.de/gp/video/storefront",
        )
        away(
            Site.Prime, "https://www.amazon.de/", "https://www.amazon.com/gp/cart", "https://primevideo.com.evil.example/",
            "https://amazon.evil.com/ap/signin", "http://www.amazon.com/ap/signin",
        )
        here(Site.Ertflix, "https://www.ertflix.gr/#/details/ERT_M002243")
        away(Site.Ertflix, "https://www.ert.gr/cookies/", "https://ertflix.gr.evil.example/")
        here(Site.Stremio, "https://web.stremio.com/#/board")
        away(Site.Stremio, "https://www.strem.io/login-fb/x")
        Site.entries.forEach { here(it, it.home) }
    }

    @Test fun takesVideosFromStremio() {
        val end = "#Intent;package=org.videolan.vlc;type=video;scheme=https;end"
        assertEquals("https://cdn.example.com/a%20b.mkv?key=1", videoForPlayer("intent://cdn.example.com/a%20b.mkv?key=1$end"))
        assertEquals("https://cdn.example.com/a", videoForPlayer("intent://cdn.example.com/a#Intent;type=video/any;scheme=https;end"))
        assertEquals("http://127.0.0.1:11470/abc/0", videoForPlayer("intent://127.0.0.1:11470/abc/0$end"))
        assertEquals("http://192.168.1.5:11470/abc/0", videoForPlayer("intent://192.168.1.5:11470/abc/0$end"))
        assertEquals("https://10.example.com/a", videoForPlayer("intent://10.example.com/a$end"))
        listOf("https://a.example/v.mkv", "intent://a.example/", "intent://a.example/#Intent;scheme=https;end", "intent:///x$end", "market://details?id=x")
            .forEach { assertNull(it, videoForPlayer(it)) }
    }

    @Test fun searchesStayOnTheirSite() = Site.entries.forEach {
        val url = it.search("Τι & πώς?")
        assertTrue(url, url.endsWith("=%CE%A4%CE%B9%20%26%20%CF%80%CF%8E%CF%82%3F"))
        assertTrue(belongsHere(it, url) && belongsHere(it, it.door))
    }

    @Test fun findsNamesTheWayPeopleType() {
        assertTrue(matches("Ο Πόλεμος των Άστρων.mkv", "αστρων πολεμοσ"))
        assertFalse(matches("Ο Πόλεμος των Άστρων.mkv", "πόλεμος ειρήνη"))
        assertFalse(matches("a.mkv", "  "))
    }

    @Test fun firstPageLeavesOutWhatIsOff() {
        fun section(title: String) = Section(title, false, false, emptyList())
        val item = Item("1", "Α", null, "Α", "", true, 0f, false, null, 0.0, false, false)
        val page = Page(Top(item, null, null, null), listOf("Συνέχισε να βλέπεις", "Επόμενα επεισόδια", "Νέα: Ταινίες", "Νέα: Σειρές (Plex)").map(::section), emptyList(), null)
        assertEquals(page, withoutParts(page, setOf("tv")))
        val left = withoutParts(page, setOf(Part.Top.name, Part.News.name))
        assertNull(left.top)
        assertEquals(listOf("Συνέχισε να βλέπεις", "Επόμενα επεισόδια"), left.sections.map { it.title })
        assertTrue(withoutParts(page, Part.entries.map { it.name }.toSet()).sections.isEmpty())
    }

    @Test fun hidesAndShowsAgain() {
        assertEquals(setOf("a", "b"), toggled(setOf("a"), "b"))
        assertEquals(setOf("a"), toggled(setOf("a", "b"), "b"))
    }

    @Test fun asksForTheDesktopPage() {
        val phone = "Mozilla/5.0 (Linux; Android 16; Pixel 9 Build/AB1; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/143.0.0.0 Mobile Safari/537.36"
        assertEquals("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36", desktopAgent(phone))
    }

    @Test fun episodesComeInOrder() {
        val names = listOf("Σειρά 10.mkv", "σειρά 2.mkv", "Άλλο.mkv", "Σειρά 2 β.mkv").sortedWith(::naturalOrder)
        assertTrue(names.indexOf("σειρά 2.mkv") < names.indexOf("Σειρά 10.mkv"))
        assertTrue(isSequel("Show S01E09 One.mkv", "Show S01E10 Two.mkv"))
        assertFalse(isSequel("Avatar.mkv", "Batman.mkv"))
        assertFalse(isSequel("a.mkv", "a.mkv"))
    }

    @Test fun formatsTimeAndModels() {
        assertEquals(listOf("0:00", "1:05", "1:02:05", "0:00"), listOf(0.0, 65.9, 3725.0, -3.0).map(::clock))
        assertEquals("gemini-9.1-pro", modelName(" models/gemini-9.1-pro "))
        assertEquals(GEMINI_MODEL, modelName("../x?y"))
    }

    @Test fun choosesWhatToTranslate() {
        fun track(language: String, codec: String, on: Boolean = false) = Track("1", "sub", "", language, codec, on, "")
        val all = listOf(track("ell", "subrip", true), track("eng", "hdmv_pgs_subtitle"), track("fre", "ass"), track("eng", "subrip"))
        assertEquals(3, chooseToTranslate(all).getOrThrow())
        assertEquals(2, chooseToTranslate(all.take(3)).getOrThrow())
        assertTrue(chooseToTranslate(all.take(2)).exceptionOrNull()!!.message!!.contains("κειμένου"))
        assertTrue(chooseToTranslate(emptyList()).isFailure)
        assertEquals(1, chooseToTranslate(listOf(track("eng", "ass"), track("", "subrip", true))).getOrThrow())
    }
}
