package app.kplayer

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.SystemClock
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.withContext
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

private val pictures = object : LruCache<String, ImageBitmap>((Runtime.getRuntime().maxMemory() / 8).toInt()) {
    override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height * 4
}

/** What did not come is not asked for again at once. */
private val missing = LruCache<String, Long>(1000)
private const val ASK_AGAIN = 300_000L
private fun isMissing(key: String) = missing.get(key)?.let { SystemClock.elapsedRealtime() - it < ASK_AGAIN } == true

@OptIn(ExperimentalCoroutinesApi::class)
private val loading = Dispatchers.IO.limitedParallelism(6)

/** A picture that may take a while; an empty place until then, and a title if it does not come. */
@Composable
fun Picture(
    key: String, modifier: Modifier = Modifier, title: String = "", scale: ContentScale = ContentScale.Crop,
    ground: Color = Raised, inset: PaddingValues = PaddingValues(), load: (() -> ImageBitmap?)?,
) {
    var gone by remember(key) { mutableStateOf(load == null || isMissing(key)) }
    val picture by produceState(pictures.get(key), key) {
        value = pictures.get(key)
        if (value != null || gone || load == null) return@produceState
        value = withContext(loading) { runCatching(load).getOrNull() }?.also { pictures.put(key, it) }
        if (value == null) {
            missing.put(key, SystemClock.elapsedRealtime())
            gone = true
        }
    }
    Box(modifier.background(ground), Alignment.Center) {
        val ready = picture
        if (ready != null) Image(ready, null, Modifier.fillMaxSize().padding(inset), contentScale = scale)
        else if (gone && title.isNotEmpty()) Text(
            // Below what may lie in the corner above.
            title, Modifier.padding(start = 8.dp, end = 8.dp, top = 26.dp, bottom = 8.dp), color = Faint, textAlign = TextAlign.Center, maxLines = 3,
            overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleSmall,
        )
    }
}

private const val PICTURE_MOST = 3_000_000

/** Reads up to a limit, and nothing at all when there is more. */
fun InputStream.readLimited(most: Int): ByteArray? {
    val out = java.io.ByteArrayOutputStream()
    val part = ByteArray(16 * 1024)
    while (true) {
        val n = read(part)
        if (n < 0) return out.toByteArray()
        out.write(part, 0, n)
        if (out.size() > most) return null
    }
}

fun download(address: String): ByteArray? {
    if (!address.startsWith("https://") && !address.startsWith("http://")) return null
    val connection = URL(address).openConnection() as HttpURLConnection
    connection.connectTimeout = 10_000
    connection.readTimeout = 15_000
    // Some places answer nobody who has no name.
    connection.setRequestProperty("User-Agent", "Mozilla/5.0 kplayer")
    try {
        if (connection.responseCode != 200 || connection.contentLengthLong > PICTURE_MOST) return null
        return connection.inputStream.use { it.readLimited(PICTURE_MOST) }
    } finally {
        connection.disconnect()
    }
}

/** Not larger than needed: some logos are as big as a poster. */
fun decode(bytes: ByteArray, width: Int): Bitmap? {
    val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, size)
    if (size.outWidth <= 0) return null
    val less = BitmapFactory.Options().apply {
        inSampleSize = 1
        while (maxOf(size.outWidth, size.outHeight) / (inSampleSize * 2) >= width) inSampleSize *= 2
    }
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, less)
}

fun sha256(text: String) = MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }

private const val LOGO_DAYS = 30L

/** From the storage of the device, else from the network. */
fun logo(context: Context, address: String): ImageBitmap? {
    val file = File(File(context.cacheDir, "logos").apply { mkdirs() }, sha256(address))
    val fresh = file.exists() && System.currentTimeMillis() - file.lastModified() < LOGO_DAYS * 86_400_000
    val bytes = if (fresh) file.readBytes() else (download(address) ?: return null)
    val picture = decode(bytes, 320)
    if (picture == null) file.delete() else if (!fresh) file.writeBytes(bytes)
    return picture?.asImageBitmap()
}
