package app.kplayer

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** What went wrong, in words for the user. */
class Problem(message: String, val signedOut: Boolean = false) : Exception(message)

/** The part shared with the desktop program, written in Rust: crates/kplayer-android. */
object Core {
    init {
        System.loadLibrary("kplayer_android")
    }

    @JvmStatic external fun start(context: Context, deviceId: String, deviceName: String, data: String)
    @JvmStatic private external fun call(request: String): String
    @JvmStatic external fun image(id: String, kind: String, width: Int): ByteArray

    /** Blocks; the answer is an object, a text, a truth value or null. */
    fun askNow(op: String, vararg fields: Pair<String, Any?>): Any? {
        val request = JSONObject().put("op", op)
        for ((name, value) in fields) request.put(name, value ?: JSONObject.NULL)
        val answer = JSONObject(call(request.toString()))
        if (answer.has("error")) {
            val text = answer.getString("error")
            throw Problem(if (text.startsWith("unknown request")) "Αυτή η έκδοση δεν το έχει ακόμα." else text, answer.optBoolean("signed_out"))
        }
        return answer.opt("ok").takeUnless { it == JSONObject.NULL }
    }

    suspend fun ask(op: String, vararg fields: Pair<String, Any?>): Any? =
        withContext(Dispatchers.IO) { askNow(op, *fields) }

    suspend fun askObject(op: String, vararg fields: Pair<String, Any?>): JSONObject =
        ask(op, *fields) as? JSONObject ?: throw Problem("Ο server δεν έδωσε απάντηση.")
}
