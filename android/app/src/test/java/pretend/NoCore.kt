package pretend

import app.kplayer.Core
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements

/** The part in Rust is not there in tests. Outside the package of the app, which is changed for them. */
@Implements(Core::class)
class NoCore {
    companion object {
        @JvmStatic @Implementation fun __staticInitializer__() {}
    }
}
