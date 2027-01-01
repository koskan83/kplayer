package app.kplayer

import android.graphics.BitmapFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.LocalIndication
import androidx.compose.material.ripple.RippleAlpha
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

val Ground = Color(0xFF0E1015)
val Raised = Color(0xFF1A1E27)
val Accent = Color(0xFF4DA3FF)
val Faint = Color(0xFFA4ABB8)

/** Buttons draw their focus by themselves, too faintly for a TV. */
@OptIn(ExperimentalMaterial3Api::class)
private val farRipple = RippleConfiguration(Color.White, RippleAlpha(draggedAlpha = 0.4f, focusedAlpha = 0.42f, hoveredAlpha = 0.1f, pressedAlpha = 0.6f))

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Look(content: @Composable () -> Unit) = MaterialTheme(
    colorScheme = darkColorScheme(
        primary = Accent, onPrimary = Color(0xFF06192E), background = Ground, onBackground = Color.White,
        surface = Ground, onSurface = Color.White, onSurfaceVariant = Faint, surfaceVariant = Raised,
        surfaceContainer = Raised, surfaceContainerHigh = Raised, surfaceContainerHighest = Color(0xFF262B37),
        secondaryContainer = Color(0xFF24344A), onSecondaryContainer = Color.White, outline = Color(0xFF4A5263),
    ),
    content = {
        val seen = @Composable { Surface(color = Ground, content = content) }
        if (byRemote) CompositionLocalProvider(LocalIndication provides Frame, LocalRippleConfiguration provides farRipple, content = seen) else seen()
    },
)

@Composable
fun Glyph(id: Int, text: String?, modifier: Modifier = Modifier, tint: Color = Color.White) =
    Icon(painterResource(id), text, modifier.size(24.dp), tint)

@Composable
fun ServerPicture(item: Item, backdrop: Boolean, width: Int, modifier: Modifier = Modifier, title: String = "") {
    val kind = if (backdrop && item.backdrop) "backdrop" else "primary"
    val load = {
        val bytes = Core.image(item.id, kind, width)
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
    }
    Picture("$kind $width ${item.id}", modifier, title, load = load.takeIf { item.image || item.backdrop })
}

/** A picture with a title below and how far it has been watched. Names of files are shown `whole`: they are often alike but for their end. */
@Composable
fun Card(title: String, about: String, wide: Boolean, progress: Float, modifier: Modifier, onClick: () -> Unit, whole: Boolean = false, picture: @Composable (Modifier) -> Unit) {
    Column(modifier.clip(RoundedCornerShape(10.dp)).clickable(onClick = onClick)) {
        Box(Modifier.fillMaxWidth().aspectRatio(if (wide) 16 / 9f else 2 / 3f).clip(RoundedCornerShape(10.dp))) {
            picture(Modifier.fillMaxSize())
            if (progress > 0) {
                Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(4.dp).background(Color(0x99000000))) {
                    Box(Modifier.fillMaxWidth(progress).fillMaxHeight().background(Accent))
                }
            }
        }
        Text(title, Modifier.padding(top = 6.dp), style = MaterialTheme.typography.bodyMedium, maxLines = if (whole) Int.MAX_VALUE else 1, overflow = TextOverflow.Ellipsis)
        Text(about, Modifier.padding(bottom = 4.dp), color = Faint, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
fun Busy() = Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }

/** Something to say in the middle of the screen, and what can be done about it. */
@Composable
fun Notice(text: String, button: String? = null, onClick: () -> Unit = {}) =
    Column(Modifier.fillMaxSize().padding(32.dp), Arrangement.spacedBy(20.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        Text(text, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyLarge)
        if (button != null) Button(onClick) { Text(button) }
    }
