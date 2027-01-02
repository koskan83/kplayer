package app.kplayer

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.util.Size
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

data class Video(val uri: Uri, val path: String, val name: String, val folder: String, val seconds: Double)

/** Asked for together: from Android 14 the user may also give only some of the videos. */
private val permissions = when {
    Build.VERSION.SDK_INT >= 34 -> arrayOf(Manifest.permission.READ_MEDIA_VIDEO, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)
    Build.VERSION.SDK_INT >= 33 -> arrayOf(Manifest.permission.READ_MEDIA_VIDEO)
    else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
}

fun mayReadVideos(context: Context) =
    permissions.any { ContextCompat.checkSelfPermission(context, it) == PackageManager.PERMISSION_GRANTED }

fun findVideos(context: Context): List<Video> {
    val columns = arrayOf(
        MediaStore.Video.Media._ID, MediaStore.Video.Media.DATA, MediaStore.Video.Media.DISPLAY_NAME,
        MediaStore.Video.Media.BUCKET_DISPLAY_NAME, MediaStore.Video.Media.DURATION,
    )
    val all = MediaStore.Video.Media.EXTERNAL_CONTENT_URI
    val found = mutableListOf<Video>()
    context.contentResolver.query(all, columns, null, null, null)?.use { row ->
        while (row.moveToNext()) {
            val path = row.getString(1) ?: continue
            val name = row.getString(2) ?: path.substringAfterLast('/')
            found += Video(ContentUris.withAppendedId(all, row.getLong(0)), path, name, row.getString(3) ?: LOOSE, row.getLong(4) / 1000.0)
        }
    }
    return found.sortedWith { a, b -> naturalOrder(a.name, b.name) }
}

@Composable
fun DeviceVideos(app: AppState) {
    val context = LocalContext.current
    var permitted by remember { mutableStateOf(mayReadVideos(context)) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { permitted = mayReadVideos(context) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) app.play(Watch.Shared(uri))
    }
    val videos by produceState<List<Video>?>(null, permitted, app.fresh) {
        if (permitted) value = withContext(Dispatchers.IO) { runCatching { findVideos(context) }.getOrDefault(emptyList()) }
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Βίντεο ${Gadget.here.of}", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
            TextButton({ pick.launch(arrayOf("*/*")) }) { Text("Άνοιγμα αρχείου") }
        }
        HiddenButton(hiddenThings(app), app.lock, Modifier.padding(horizontal = 16.dp))
        val list = videos
        when {
            !permitted -> Notice("Για να φαίνονται εδώ τα βίντεο ${Gadget.here.of}, το kplayer χρειάζεται την άδειά σου να τα διαβάζει.", "Άδεια") { ask.launch(permissions) }
            list == null -> Busy()
            list.isEmpty() -> Notice("Δεν βρέθηκαν βίντεο ${Gadget.here.on}.")
            else -> LazyVerticalGrid(
                GridCells.Adaptive(168.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val seen = list.groupBy { it.folder }.filterKeys { it !in app.outFolders }
                    .toList().sortedBy { (folder, _) -> folder !in app.hiddenFolders }
                for ((folder, inside) in seen) {
                    item(span = { GridItemSpan(maxLineSpan) }) { FolderLine(app.lock, folderTitle(folder), folder in app.hiddenFolders) { app.toggleFolder(folder) } }
                    items(inside, { it.uri.toString() }) { video -> VideoCard(app, video, inside) }
                }
            }
        }
    }
}

@Composable
private fun FolderLine(lock: Lock, text: String, hidden: Boolean, toggle: () -> Unit) =
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(if (hidden) "$text (κρυμμένος)" else text, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
        HideButton(lock, hidden, toggle)
    }

/** What is written below the picture of a video. */
fun textsOf(app: AppState, video: Video): Pair<String, String> {
    val at = app.store.position(video.path)
    return video.name.substringBeforeLast('.') to if (at > 0) "${clock(at)} από ${clock(video.seconds)}" else clock(video.seconds)
}

@Composable
fun VideoCard(app: AppState, video: Video, folder: List<Video>, modifier: Modifier = Modifier, room: Dp = 0.dp) {
    val context = LocalContext.current
    val at = app.store.position(video.path)
    val progress = if (video.seconds > 0) (at / video.seconds).toFloat().coerceIn(0f, 1f) else 0f
    val (title, about) = textsOf(app, video)
    Card(title, about, true, progress, modifier, { app.play(Watch.Local(video, folder)) }, room) { place ->
        Picture("video ${video.uri}", place) {
            if (Build.VERSION.SDK_INT >= 29) context.contentResolver.loadThumbnail(video.uri, Size(480, 270), null).asImageBitmap()
            else @Suppress("DEPRECATION") MediaStore.Video.Thumbnails.getThumbnail(
                context.contentResolver, ContentUris.parseId(video.uri), MediaStore.Video.Thumbnails.MINI_KIND, null,
            )?.asImageBitmap()
        }
    }
}

/** The folder of videos that are in none. It is remembered by this name when it is hidden, so it stays the same everywhere. */
private const val LOOSE = "Κινητό"

fun folderTitle(folder: String) = if (folder == LOOSE) Gadget.here.title else folder
