package app.kplayer

import android.content.SharedPreferences
import android.os.SystemClock
import android.util.Base64
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.PBEKeySpec

private const val ROUNDS = 120_000
private const val FREE_TRIES = 5
private const val WAIT = 30_000L
const val PIN_LEAST = 4
const val PIN_MOST = 12

/** Keeps what is hidden behind a number. Only a digest of the number is saved. */
class Lock(private val saved: SharedPreferences, private val now: () -> Long = SystemClock::elapsedRealtime) {
    /** Whether there is a number. */
    var chosen by mutableStateOf(saved.contains("pin"))
        private set
    /** What is hidden can be seen, until the user leaves the app. */
    var open by mutableStateOf(false)
        private set
    /** Takes what was hidden off the screen. */
    var closed: () -> Unit = {}
    /** Starting the app again does not help someone who guesses. */
    private var failedAt = now()

    private fun digest(pin: String, salt: ByteArray) =
        SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(PBEKeySpec(pin.toCharArray(), salt, ROUNDS, 256)).encoded

    suspend fun choose(pin: String) {
        val salt = ByteArray(16).also(SecureRandom()::nextBytes)
        val made = withContext(Dispatchers.Default) { digest(pin, salt) }
        saved.edit {
            putString("pin", Base64.encodeToString(salt + made, Base64.NO_WRAP))
            remove("pin_tries")
        }
        chosen = true
    }

    /** What to tell the user, or nothing if it has opened. */
    suspend fun unlock(pin: String): String? {
        val left = failedAt + WAIT - now()
        if (saved.getInt("pin_tries", 0) >= FREE_TRIES && left > 0) return "Πολλές λάθος προσπάθειες. Δοκίμασε ξανά σε ${(left + 999) / 1000} δευτερόλεπτα."
        // Counted before the answer, so that ending the app in between does not help either.
        saved.edit(commit = true) { putInt("pin_tries", saved.getInt("pin_tries", 0) + 1) }
        val known = Base64.decode(saved.getString("pin", ""), Base64.NO_WRAP)
        val made = withContext(Dispatchers.Default) { digest(pin, known.copyOf(16)) }
        if (!MessageDigest.isEqual(made, known.copyOfRange(16, known.size))) {
            failedAt = now()
            return "Λάθος PIN."
        }
        saved.edit { remove("pin_tries") }
        open = true
        return null
    }

    /** Right after the user has chosen a number. */
    fun openNow() { open = true }

    fun close() {
        if (!open) return
        open = false
        closed()
    }
}

/** Asks for the number, or for a new one twice. */
@Composable
fun PinDialog(lock: Lock, choose: Boolean, dismiss: () -> Unit, done: () -> Unit) {
    var pin by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var problem by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val (first, second) = remember { FocusRequester() to FocusRequester() }
    val ready = !busy && pin.length >= PIN_LEAST && (!choose || again.isNotEmpty())
    fun go() {
        if (!ready) return
        if (choose && pin != again) {
            again = ""
            problem = "Τα δύο PIN δεν είναι ίδια."
            return
        }
        busy = true
        scope.launch {
            problem = if (choose) { lock.choose(pin); null } else lock.unlock(pin)
            busy = false
            pin = ""
            if (problem == null) done()
        }
    }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(if (choose) "Διάλεξε PIN" else "Κρυμμένοι φάκελοι") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    if (choose) "Με αυτό θα ανοίγεις ό,τι έχεις κρύψει. Τουλάχιστον $PIN_LEAST ψηφία. Μην το ξεχάσεις: δεν μπορεί να βρεθεί."
                    else "Γράψε το PIN σου.",
                )
                PinField(pin, "PIN", first, if (choose) ImeAction.Next else ImeAction.Done, { if (choose) second.requestFocus() else go() }) { pin = it }
                if (choose) PinField(again, "Ξανά το PIN", second, ImeAction.Done, ::go) { again = it }
                problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = { TextButton(::go, enabled = ready) { Text("Εντάξει") } },
        dismissButton = { TextButton(dismiss) { Text("Άκυρο") } },
    )
    LaunchedEffect(Unit) { first.requestFocus() }
}

@Composable
private fun PinField(value: String, label: String, focus: FocusRequester, action: ImeAction, go: () -> Unit, change: (String) -> Unit) =
    OutlinedTextField(
        value, { text -> change(text.filter { it in '0'..'9' }.take(PIN_MOST)) }, Modifier.fillMaxWidth().focusRequester(focus).testTag(label),
        label = { Text(label) }, singleLine = true, visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = action),
        keyboardActions = KeyboardActions { go() },
    )

/** Hides something, or shows it to everyone again. The first time the user chooses a number. */
@Composable
fun HideButton(lock: Lock, hidden: Boolean, toggle: () -> Unit) {
    var asking by remember { mutableStateOf(false) }
    TextButton({ if (hidden || lock.chosen) toggle() else asking = true }) { Text(if (hidden) "Εμφάνιση σε όλους" else "Απόκρυψη") }
    if (asking) PinDialog(lock, true, { asking = false }) { asking = false; toggle() }
}
