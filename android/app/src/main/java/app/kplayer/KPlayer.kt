package app.kplayer

import android.app.Activity
import android.app.Application
import android.os.Build
import android.os.Bundle
import android.util.Base64
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import java.io.File
import java.security.KeyStore

class KPlayer : Application() {
    lateinit var store: Store
        private set

    /** Outlives the screens, so that the last report to a server is not lost. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    val updates = Updates(scope, { op, fields -> Core.ask(op, *fields) }) { costlyConnection(this) }

    /** One request at a time: a video has to be reported as stopped before the next one begins. */
    @OptIn(ExperimentalCoroutinesApi::class)
    val inOrder = Dispatchers.IO.limitedParallelism(1)

    /** The certificates that Android and the user trust, for mpv, which cannot ask for them. */
    lateinit var certificates: Deferred<File?>
        private set

    override fun onCreate() {
        super.onCreate()
        store = Store(this)
        Gadget.look(this)
        registerActivityLifecycleCallbacks(object : ActivityLifecycleCallbacks {
            private val shown = mutableSetOf<Activity>()
            override fun onActivityStarted(activity: Activity) { shown += activity }
            override fun onActivityStopped(activity: Activity) {
                shown -= activity
                // The user has left, or the screen is off. A small window over other apps does not count.
                if (shown.all { it.isInPictureInPictureMode } && !activity.isChangingConfigurations) store.lock.close()
            }
            override fun onActivityCreated(activity: Activity, state: Bundle?) {}
            override fun onActivityResumed(activity: Activity) {}
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
            override fun onActivityDestroyed(activity: Activity) {}
        })
        Core.start(this, store.deviceId, "${Build.MANUFACTURER} ${Build.MODEL}", filesDir.path)
        certificates = scope.async(Dispatchers.IO) { exportCertificates() }
    }

    private fun exportCertificates(): File? = try {
        val trusted = KeyStore.getInstance("AndroidCAStore").apply { load(null) }
        val file = File(filesDir, "certificates.pem")
        file.bufferedWriter().use { out ->
            for (alias in trusted.aliases()) {
                val certificate = trusted.getCertificate(alias) ?: continue
                out.write("-----BEGIN CERTIFICATE-----\n")
                out.write(Base64.encodeToString(certificate.encoded, Base64.DEFAULT))
                out.write("-----END CERTIFICATE-----\n")
            }
        }
        file
    } catch (e: Exception) {
        Log.e("kplayer", "certificates", e)
        null
    }
}
