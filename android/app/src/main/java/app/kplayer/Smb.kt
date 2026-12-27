package app.kplayer

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaDataSource
import android.media.MediaMetadataRetriever
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.system.ErrnoException
import android.system.OsConstants
import android.util.Log
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import jcifs.CIFSContext
import jcifs.config.PropertyConfiguration
import jcifs.context.BaseContext
import jcifs.smb.NtlmPasswordAuthenticator
import jcifs.smb.SmbAuthException
import jcifs.RuntimeCIFSException
import jcifs.SmbConstants
import jcifs.smb.SmbException
import jcifs.smb.SmbFile
import jcifs.smb.SmbRandomAccessFile
import org.json.JSONObject
import java.io.Closeable
import java.io.File
import java.io.IOException
import java.util.Properties
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Semaphore

/** A computer, or a folder that it shares, and how to sign in there. Without a name it is as a guest. */
class NetPlace(val address: String, val user: String, val password: String) {
    val title get() = netName(address)
    fun json(): JSONObject = JSONObject().put("address", address).put("user", user).put("password", password)
}

fun readPlace(o: JSONObject) = NetPlace(o.getString("address"), o.optString("user"), o.optString("password"))

/** Addresses of folders end in a slash. */
data class NetFolder(val address: String) { val name get() = netName(address) }

data class NetFile(val address: String, val size: Long, val changed: Long) {
    val name get() = netName(address)
    val title get() = name.substringBeforeLast('.')
}

class Inside(val folders: List<NetFolder>, val videos: List<NetFile>)

fun netName(address: String) = address.trimEnd('/').substringAfterLast('/')

private val videoEndings = setOf(
    "mkv", "mk3d", "webm", "mp4", "m4v", "mov", "qt", "avi", "divx", "wmv", "asf", "flv", "f4v", "ts", "m2ts", "mts", "m2t",
    "tp", "trp", "mpg", "mpeg", "mpe", "m1v", "m2v", "vob", "evo", "mod", "tod", "vro", "ogv", "ogm", "3gp", "3g2", "rm",
    "rmvb", "mxf", "gxf", "dv", "nut", "nuv", "nsv", "wtv", "amv", "ivf", "h264", "264", "h265", "265", "hevc", "avc",
    "y4m", "mj2", "mjpg", "mjpeg", "bik", "smk", "insv", "lrv",
)
private val subtitleEndings = setOf("srt", "ass", "ssa", "vtt")
private fun ending(name: String) = name.substringAfterLast('.', "").lowercase()
fun isVideo(name: String) = ending(name) in videoEndings

private val hostRule = Regex("""[\p{L}\p{N}._-]+(:\d{1,5})?|\[[0-9A-Fa-f:.]+](:\d{1,5})?""")

private val otherPort = Regex("""smb://[^/]+:(?!0*445/)\d+/""")

/** What was typed, such as `\\nas\video` or `192.168.1.10/video`, as an address; null when it is none. */
fun cleanAddress(typed: String): String? {
    val text = typed.trim().replace('\\', '/')
    val rest = if (text.startsWith("smb:", true)) text.drop(4) else if ("://" in text) return null else text
    val parts = rest.split('/').map { it.trim() }.filter { it.isNotEmpty() }
    val host = parts.firstOrNull()?.takeIf(hostRule::matches) ?: return null
    if (parts.any { it == ".." || it == "." }) return null
    return (listOf(host.lowercase()) + parts.drop(1)).joinToString("/", "smb://", "/")
}

/** Subtitles that belong to a video: `Film.srt`, `Film.el.srt`. With the language that their name tells. */
fun subtitleLanguage(video: String, file: String): String? {
    val (stem, name) = video.substringBeforeLast('.') to file.substringBeforeLast('.')
    if (ending(file) !in subtitleEndings || !name.startsWith(stem, true)) return null
    val rest = name.drop(stem.length)
    if (rest.isNotEmpty() && rest[0] !in ".-_ ") return null
    return rest.split('.', '-', '_', ' ').firstOrNull { it.length in 2..3 && it.all(Char::isLetter) && languageName(it).let { n -> n.isNotEmpty() && n != it.uppercase() } }?.lowercase() ?: ""
}

/** Folders of other computers, by SMB 2 and 3. The older one is not safe, so it is not spoken. Everything here waits for the network. */
object Smb {
    private val named by lazy { base(false) }
    private val guests by lazy { base(true) }

    private fun base(guest: Boolean) =
        BaseContext(PropertyConfiguration(Properties().apply {
            setProperty("jcifs.smb.client.minVersion", "SMB202")
            setProperty("jcifs.smb.client.maxVersion", "SMB311")
            setProperty("jcifs.smb.client.connTimeout", "7000")
            setProperty("jcifs.smb.client.responseTimeout", "15000")
            setProperty("jcifs.smb.client.soTimeout", "35000")
            // Most servers take whoever they do not know for a guest, but not one who claims to be GUEST.
            setProperty("jcifs.smb.client.guestUsername", "kplayer")
            // Only large companies have these, and looking for them takes long.
            setProperty("jcifs.smb.client.dfs.disabled", "true")
            // Guests have no key to sign with, and would not see what is shared.
            if (guest) setProperty("jcifs.smb.client.ipcSigningEnforced", "false")
        }))

    private val contexts = ConcurrentHashMap<Pair<String, String>, CIFSContext>()
    /** Computers where a guest has to be called so. */
    private val namedGuest = ConcurrentHashMap.newKeySet<String>()

    private fun host(address: String) = address.substringAfter("://").substringBefore('/')

    private fun context(place: NetPlace, address: String) = if (place.user.isBlank() && host(address) in namedGuest) guests.withCredentials(NtlmPasswordAuthenticator("", "GUEST", "", NtlmPasswordAuthenticator.AuthenticationType.GUEST))
    else contexts.getOrPut(place.user to place.password) {
        if (place.user.isBlank()) guests.withGuestCrendentials()
        else {
            val domain = place.user.substringBefore('\\', "").ifEmpty { null }
            named.withCredentials(NtlmPasswordAuthenticator(domain, place.user.substringAfter('\\'), place.password))
        }
    }

    fun file(place: NetPlace, address: String) = SmbFile(address, context(place, address))

    fun list(place: NetPlace, address: String): Inside = told {
        try {
            read(place, address)
        } catch (e: SmbAuthException) {
            if (place.user.isNotBlank() || !namedGuest.add(host(address))) throw e
            try {
                read(place, address)
            } catch (_: IOException) {
                namedGuest -= host(address)
                throw e
            }
        }
    }

    private fun read(place: NetPlace, address: String): Inside {
        // For what a computer shares jcifs asks at the usual port only, which may be another server.
        if (otherPort.matches(address)) throw Problem("Με δική του θύρα χρειάζεται και ο φάκελος, π.χ. ${netName(address)}/video.")
        val (folders, videos) = mutableListOf<NetFolder>() to mutableListOf<NetFile>()
        file(place, address).use { folder ->
            folder.listFiles().forEach { found ->
                found.use {
                    val name = it.name.trimEnd('/')
                    // To tell this of a share it has to be opened, which may not be allowed: no reason to miss the others.
                    val type = runCatching { it.type }.getOrDefault(SmbConstants.TYPE_SHARE)
                    val share = type == SmbConstants.TYPE_SHARE
                    when {
                        // Those with a dollar are for administrators; printers are no folders.
                        name.endsWith('$') || name.startsWith('.') || !share && type != SmbConstants.TYPE_FILESYSTEM -> {}
                        !share && it.attributes and (SmbConstants.ATTR_HIDDEN or SmbConstants.ATTR_SYSTEM) != 0 -> {}
                        share || it.isDirectory -> folders += NetFolder("$address$name/")
                        isVideo(name) -> videos += NetFile("$address$name", it.length(), it.lastModified())
                    }
                }
            }
        }
        return Inside(folders.sortedWith { a, b -> naturalOrder(a.name, b.name) }, videos.sortedWith { a, b -> naturalOrder(a.name, b.name) })
    }

    /** Brings the subtitles that lie next to a video: files here, with their languages. */
    fun subtitles(context: Context, place: NetPlace, video: NetFile): List<Triple<File, String, String>> {
        val folder = video.address.substringBeforeLast('/') + "/"
        val here = File(context.cacheDir, "network-subtitles/${sha256(video.address).take(24)}")
        return file(place, folder).use { it.listFiles() }.mapNotNull { found ->
            found.use {
                val language = subtitleLanguage(video.name, it.name) ?: return@mapNotNull null
                val bytes = runCatching { it.inputStream.use { from -> from.readLimited(SUBTITLE_MOST) } }.getOrNull() ?: return@mapNotNull null
                here.mkdirs()
                val name = it.name.replace(Regex("""[\\/:*?"<>|]"""), "_").takeLast(120)
                Triple(File(here, name).apply { writeBytes(bytes) }, language, it.name.substringBeforeLast('.'))
            }
        }
    }

    private const val SUBTITLE_MOST = 5_000_000

    /** A file that Android and mpv read like any other, while its bytes come from the network. */
    fun open(context: Context, place: NetPlace, video: NetFile): ParcelFileDescriptor = told {
        val reader = SmbReader(place, video.address)
        val thread = HandlerThread("network file").apply { start() }
        val answers = object : ProxyFileDescriptorCallback() {
            override fun onGetSize() = reader.size
            override fun onRead(offset: Long, size: Int, data: ByteArray) = try {
                reader.read(offset, data, 0, size)
            } catch (_: IOException) {
                throw ErrnoException("read", OsConstants.EIO)
            }
            override fun onRelease() {
                reader.close()
                thread.quitSafely()
            }
        }
        try {
            context.getSystemService(StorageManager::class.java).openProxyFileDescriptor(ParcelFileDescriptor.MODE_READ_ONLY, answers, Handler(thread.looper))
        } catch (e: IOException) {
            answers.onRelease()
            throw e
        }
    }

    /** Making one takes a decoder and some megabytes of the video. */
    private val making = Semaphore(2)

    fun picture(context: Context, place: NetPlace, video: NetFile): ImageBitmap? {
        val kept = File(File(context.cacheDir, "network-pictures").apply { mkdirs() }, sha256("${video.address} ${video.size} ${video.changed}"))
        if (kept.exists()) return BitmapFactory.decodeFile(kept.path)?.asImageBitmap()
        making.acquire()
        val picture = try {
            frame(place, video)
        } finally {
            making.release()
        } ?: return null
        kept.outputStream().use { picture.compress(Bitmap.CompressFormat.JPEG, 80, it) }
        return picture.asImageBitmap()
    }

    private fun frame(place: NetPlace, video: NetFile): Bitmap? {
        val reader = SmbReader(place, video.address)
        val source = object : MediaDataSource() {
            override fun getSize() = reader.size
            override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
                if (size == 0) return 0
                return reader.read(position, buffer, offset, size).takeIf { it > 0 } ?: -1
            }
            override fun close() = reader.close()
        }
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(source)
            val seconds = (retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0) / 1000
            // The beginning is often black.
            val at = minOf(seconds / 10, 300) * 1_000_000
            val sync = MediaMetadataRetriever.OPTION_CLOSEST_SYNC
            if (Build.VERSION.SDK_INT >= 27) return retriever.getScaledFrameAtTime(at, sync, 480, 270)
            val whole = retriever.getFrameAtTime(at, sync) ?: return null
            return Bitmap.createScaledBitmap(whole, 480, (480L * whole.height / whole.width).toInt().coerceAtLeast(1), true)
        } finally {
            retriever.release()
            source.close()
        }
    }

    /** Says in words what went wrong. */
    private fun <T> told(what: () -> T): T = try {
        what()
    } catch (e: Exception) {
        // jcifs also has some that are no IOException.
        if (e !is IOException && e !is RuntimeCIFSException) throw e
        Log.w("kplayer", "network folder", e)
        throw Problem(why(e))
    }

    private fun why(e: Throwable): String {
        val all = generateSequence(e) { it.cause.takeIf { c -> c !== it } }.take(8).toList()
        val status = (all.firstOrNull { it is SmbException } as? SmbException)?.ntStatus
        return when {
            all.any { it is SmbAuthException } -> "Λάθος όνομα ή κωδικός, ή δεν έχεις πρόσβαση εδώ. Αν ο φάκελος δέχεται μόνο κρυπτογραφημένη σύνδεση, το kplayer δεν μπορεί να τον ανοίξει."
            all.any { it is java.net.UnknownHostException } -> "Δεν βρέθηκε αυτός ο υπολογιστής. Δοκίμασε με τη διεύθυνση IP του."
            status in GONE -> "Ο φάκελος ή το αρχείο δεν υπάρχει πια."
            all.any { it is java.net.ConnectException || it is java.net.SocketTimeoutException || it is java.net.NoRouteToHostException || it is jcifs.util.transport.TransportException } ->
                "Ο υπολογιστής δεν απαντά. Είναι ανοιχτός και στο ίδιο δίκτυο;"
            else -> "Δεν άνοιξε: ${e.message}"
        }
    }

    /** No such file, no such path, no such share. */
    private val GONE = setOf(0xC0000034.toInt(), 0xC000003A.toInt(), 0xC00000CC.toInt(), 0xC000000F.toInt())
}

private const val BLOCK = 1 shl 20
private const val BLOCKS = 6

/** Reads anywhere in a file, in large pieces: whoever plays a video asks for many small ones. */
class SmbReader(private val place: NetPlace, private val address: String) : Closeable {
    private var file: SmbRandomAccessFile? = open()
    val size: Long = file!!.length()
    private val blocks = object : LinkedHashMap<Long, ByteArray>(8, 0.75f, true) {
        override fun removeEldestEntry(eldest: Map.Entry<Long, ByteArray>) = this.size > BLOCKS
    }
    private var closed = false

    private fun open() = SmbRandomAccessFile(Smb.file(place, address), "r")

    /** How many bytes there were: fewer only at the end. */
    @Synchronized
    fun read(from: Long, into: ByteArray, at: Int, count: Int): Int {
        var done = 0
        while (done < count && from + done < size) {
            val spot = from + done
            val block = block(spot / BLOCK)
            val start = (spot % BLOCK).toInt()
            val n = minOf(count - done, block.size - start)
            block.copyInto(into, at + done, start, start + n)
            done += n
        }
        return done
    }

    private fun block(number: Long) = blocks[number] ?: try {
        fetch(number)
    } catch (e: IOException) {
        if (closed) throw e
        // The Wi-Fi may have been away for a moment.
        runCatching { file?.close() }
        file = null
        file = open()
        fetch(number)
    }.also { blocks[number] = it }

    private fun fetch(number: Long): ByteArray {
        val file = file ?: throw IOException("closed")
        val start = number * BLOCK
        val bytes = ByteArray(minOf(BLOCK.toLong(), size - start).toInt())
        file.seek(start)
        var done = 0
        while (done < bytes.size) {
            val n = file.read(bytes, done, bytes.size - done)
            if (n <= 0) throw IOException("the file has become shorter")
            done += n
        }
        return bytes
    }

    @Synchronized
    override fun close() {
        closed = true
        runCatching { file?.close() }
        file = null
        blocks.clear()
    }
}
