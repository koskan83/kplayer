package app.kplayer

import android.content.Context
import android.content.pm.PackageManager
import android.content.res.Configuration

/** What the app runs on, and how it is called in a sentence. */
enum class Gadget(val title: String, val of: String, val on: String, val icon: Int) {
    Phone("Κινητό", "του κινητού", "στο κινητό", R.drawable.phone),
    Tablet("Tablet", "του tablet", "στο tablet", R.drawable.tablet),
    Computer("Υπολογιστής", "του υπολογιστή", "στον υπολογιστή", R.drawable.computer),
    // «Τηλεόραση» are already the channels.
    Tv("Συσκευή", "της συσκευής", "στη συσκευή", R.drawable.computer);

    companion object {
        /** Known once the app has begun. */
        var here = Phone
            private set

        fun look(context: Context) { here = of(context) }

        fun of(context: Context): Gadget {
            val has = { feature: String -> context.packageManager.hasSystemFeature(feature) }
            val setup = context.resources.configuration
            val mode = setup.uiMode and Configuration.UI_MODE_TYPE_MASK
            return when {
                mode == Configuration.UI_MODE_TYPE_TELEVISION || has(PackageManager.FEATURE_LEANBACK) -> Tv
                // Chromebooks, and Android on a computer.
                has(PackageManager.FEATURE_PC) || has("org.chromium.arc") -> Computer
                setup.smallestScreenWidthDp >= 600 -> Tablet
                else -> Phone
            }
        }
    }
}
