package app.kplayer

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import androidx.core.content.edit
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private const val KEY = "kplayer"
private const val CIPHER = "AES/GCM/NoPadding"
const val GEMINI_MODEL = "gemini-3.1-flash-lite"

/** What is remembered between runs. Tokens and keys are locked with a key that never leaves the Android Keystore. */
class Store(context: Context) {
    private val plain = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    private val secret = context.getSharedPreferences("secrets", Context.MODE_PRIVATE)
    private val subs = context.getSharedPreferences("subtitles", Context.MODE_PRIVATE)
    private val left = context.getSharedPreferences("positions", Context.MODE_PRIVATE)

    val lock = Lock(plain)

    val deviceId: String = plain.getString("device_id", null)
        ?: UUID.randomUUID().toString().replace("-", "").also { id -> plain.edit { putString("device_id", id) } }

    var subScale: Float
        get() = plain.getFloat("sub_scale", 1f)
        set(value) = plain.edit { putFloat("sub_scale", value) }

    var geminiModel: String
        get() = plain.getString("gemini_model", null) ?: GEMINI_MODEL
        set(value) = plain.edit { putString("gemini_model", modelName(value)) }

    var geminiKey: String?
        get() = read("gemini")
        set(value) = write("gemini", value)

    /** Keys of the user for more subtitles. */
    var openSubtitlesKey: String?
        get() = read("opensubtitles")
        set(value) = write("opensubtitles", value)

    var subdlKey: String?
        get() = read("subdl")
        set(value) = write("subdl", value)

    /** Lists of channels that the user has added. Locked away, as such an address often has a password inside. */
    var tvLists: List<String>
        get() = read("tv_lists")?.let { JSONArray(it).texts() } ?: emptyList()
        set(value) = write("tv_lists", if (value.isEmpty()) null else JSONArray(value).toString())

    /** Folders of the network, with what is needed to open them. */
    var networkPlaces: List<NetPlace>
        get() = read("network")?.let { JSONArray(it).map(::readPlace) } ?: emptyList()
        set(value) = write("network", if (value.isEmpty()) null else JSONArray(value.map { it.json() }).toString())

    var tvFavourites: Set<String>
        get() = plain.getStringSet("tv_favourites", null)?.toSet() ?: emptySet()
        set(value) = plain.edit { putStringSet("tv_favourites", value) }

    /** The channels watched last, newest first. */
    val tvLast: List<String> get() = JSONArray(plain.getString("tv_last", null) ?: "[]").texts()
    fun noteChannel(id: String) = plain.edit { putString("tv_last", JSONArray((listOf(id) + (tvLast - id)).take(6)).toString()) }

    fun gesture(which: Gesture) = plain.getBoolean("gesture_${which.name}", true)
    fun setGesture(which: Gesture, on: Boolean) = plain.edit { putBoolean("gesture_${which.name}", on) }

    var jumpSeconds: Int
        get() = plain.getInt("jump_seconds", 10)
        set(value) = plain.edit { putInt("jump_seconds", value) }

    /** The gestures have been explained once. */
    var helped: Boolean
        get() = plain.getBoolean("helped", false)
        set(value) = plain.edit { putBoolean("helped", value) }

    /** Of the player's window only. Below nothing: whatever the device has. */
    var brightness: Float
        get() = plain.getFloat("brightness", -1f)
        set(value) = plain.edit { putFloat("brightness", value) }

    var aspect: Aspect
        get() = Aspect.entries.find { it.name == plain.getString("aspect", null) } ?: Aspect.Fit
        set(value) = plain.edit { putString("aspect", value.name) }

    var turn: Turn
        get() = Turn.entries.find { it.name == plain.getString("turn", null) } ?: Turn.Sideways
        set(value) = plain.edit { putString("turn", value.name) }

    /** Whether the end of the time line says how much is left. */
    var showLeft: Boolean
        get() = plain.getBoolean("show_left", false)
        set(value) = plain.edit { putBoolean("show_left", value) }

    /** Goes on in a small window when the user leaves. */
    var smallWindow: Boolean
        get() = plain.getBoolean("small_window", false)
        set(value) = plain.edit { putBoolean("small_window", value) }

    /** Looks for new versions by itself. */
    var updates: Boolean
        get() = plain.getBoolean("updates", true)
        set(value) = plain.edit { putBoolean("updates", value) }

    /** Until the app ends: nobody wants yesterday's speed. */
    var speed = 1.0

    /** Subtitles that the user has found for a video, the last one first: file, language and title. */
    fun subtitles(video: String): List<JSONObject> = JSONArray(subs.getString(video, null) ?: "[]").map { it }
        .filter { File(it.optString("file")).exists() }

    fun noteSubtitle(video: String, file: String, language: String, title: String) = subs.edit {
        val new = JSONObject().put("file", file).put("language", language).put("title", title)
        putString(video, JSONArray((listOf(new) + subtitles(video).filter { it.optString("file") != file }).take(5)).toString())
    }

    /** url, user_id, user_name and token. */
    var jellyfin: JSONObject?
        get() = read("jellyfin")?.let(::JSONObject)
        set(value) = write("jellyfin", value?.toString())

    var plex: JSONObject?
        get() = read("plex")?.let(::JSONObject)
        set(value) = write("plex", value?.toString())

    /** The address stays after signing out. */
    var server: String
        get() = plain.getString("server", "")!!
        set(value) = plain.edit { putString("server", value) }

    fun desktopPage(site: Site) = plain.getBoolean("desktop_${site.name}", site.desktop)
    fun setDesktopPage(site: Site, on: Boolean) = plain.edit { putBoolean("desktop_${site.name}", on) }

    /** What the user has switched off: keys of tabs, and names of parts of the first page. */
    var switchedOff: Set<String>
        get() = plain.getStringSet("switched_off", null)?.toSet() ?: emptySet()
        set(value) = plain.edit { putStringSet("switched_off", value) }

    /** Folders of the device, by name, that the user does not want to see. */
    var hiddenFolders: Set<String>
        get() = plain.getStringSet("hidden_folders", null)?.toSet() ?: emptySet()
        set(value) = plain.edit { putStringSet("hidden_folders", value) }

    /** The same for the libraries of the servers, by id. */
    var hiddenLibraries: Set<String>
        get() = plain.getStringSet("hidden_libraries", null)?.toSet() ?: emptySet()
        set(value) = plain.edit { putStringSet("hidden_libraries", value) }

    /** Whether the user is signed in to a site, as far as we know. */
    fun signedInTo(site: Site) = plain.getBoolean("signed_${site.name}", false)
    fun noteSignedIn(site: Site, yes: Boolean) = plain.edit { putBoolean("signed_${site.name}", yes) }

    fun position(video: String) = left.getFloat(video, 0f).toDouble()

    fun note(video: String, position: Double, duration: Double) = left.edit {
        // Credits at the end do not need watching, and a few seconds do not count as having begun.
        val ended = duration > 0 && position >= duration * 0.95
        if (ended || position < 15) remove(video) else putFloat(video, position.toFloat())
    }

    private fun key(): SecretKey {
        val keys = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keys.getKey(KEY, null) as? SecretKey)?.let { return it }
        val use = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec = KeyGenParameterSpec.Builder(KEY, use)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply { init(spec) }.generateKey()
    }

    @Synchronized
    private fun write(name: String, value: String?) {
        if (value.isNullOrEmpty()) return secret.edit { remove(name) }
        val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.ENCRYPT_MODE, key()) }
        val locked = cipher.iv + cipher.doFinal(value.toByteArray())
        secret.edit { putString(name, Base64.encodeToString(locked, Base64.NO_WRAP)) }
    }

    @Synchronized
    private fun read(name: String): String? {
        val locked = Base64.decode(secret.getString(name, null) ?: return null, Base64.NO_WRAP)
        return try {
            val cipher = Cipher.getInstance(CIPHER)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, locked, 0, 12))
            String(cipher.doFinal(locked, 12, locked.size - 12))
        } catch (e: Exception) {
            // The user has to sign in again.
            Log.w("kplayer", "$name cannot be read: ${e.javaClass.simpleName}")
            null
        }
    }
}

/** Only what can stand in an address; an empty name gives the usual model. */
fun modelName(text: String): String {
    val name = text.trim().removePrefix("models/")
    val good = name.isNotEmpty() && name.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it in "-._" }
    return if (good) name else GEMINI_MODEL
}
