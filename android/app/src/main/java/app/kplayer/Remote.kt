package app.kplayer

import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.key.*
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.invalidateDraw
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** Whether everything has to be done with the arrows of a remote. */
val byRemote get() = Gadget.here == Gadget.Tv

/** A frame that can be seen from the sofa. The usual sign of the focus is only a slightly lighter shade. */
object Frame : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = Node(interactionSource)
    override fun equals(other: Any?) = other === this
    override fun hashCode() = 1

    private class Node(private val source: InteractionSource) : Modifier.Node(), DrawModifierNode {
        private var focused = false
        private var pressed = false

        override fun onAttach() {
            coroutineScope.launch {
                source.interactions.collect {
                    when (it) {
                        is FocusInteraction.Focus -> focused = true
                        is FocusInteraction.Unfocus -> focused = false
                        is PressInteraction.Press -> pressed = true
                        is PressInteraction.Release, is PressInteraction.Cancel -> pressed = false
                    }
                    invalidateDraw()
                }
            }
        }

        override fun ContentDrawScope.draw() {
            drawContent()
            if (pressed || focused) drawRect(Color.White.copy(alpha = if (pressed) 0.3f else 0.14f))
            if (!focused) return
            // Inside, because most things are cut at their edges.
            val wide = 3.dp.toPx()
            drawRoundRect(Color.White, Offset(wide / 2, wide / 2), Size(size.width - wide, size.height - wide), CornerRadius(9.dp.toPx()), style = Stroke(wide))
        }
    }
}

/** Also when the window has only just opened: until it is drawn it gives the focus to its first button. */
suspend fun FocusRequester.take() = repeat(3) {
    runCatching { requestFocus() }
    withFrameNanos {}
}

/** What had the focus on a page, so that coming back leads there and not to the beginning. */
class Trail {
    var last: String? = null
    /** The page has just opened, and nothing on it has the focus yet. */
    var wanted by mutableStateOf(false)
}

val LocalTrail = staticCompositionLocalOf<Trail?> { null }

/** Takes the focus when its page opens, if it had it before, or if it is the `first` thing to press there. */
fun Modifier.remembered(key: String, first: Boolean = false): Modifier = if (!byRemote) this else composed {
    val trail = LocalTrail.current ?: return@composed Modifier
    val focus = remember { FocusRequester() }
    LaunchedEffect(trail, trail.wanted) {
        if (!trail.wanted || trail.last != key && !(first && trail.last == null)) return@LaunchedEffect
        trail.wanted = false
        runCatching { focus.requestFocus() }
    }
    Modifier.focusRequester(focus).onFocusChanged { if (it.hasFocus) trail.last = key }
}

/** Sliders take up and down too, and never let go of the focus. */
fun Modifier.letsGo(sideways: ((forward: Boolean) -> Unit)? = null): Modifier = composed {
    val focus = LocalFocusManager.current
    onPreviewKeyEvent { event ->
        val down = event.type == KeyEventType.KeyDown
        when (event.key) {
            Key.DirectionUp -> { if (down) focus.moveFocus(FocusDirection.Up); true }
            Key.DirectionDown -> { if (down) focus.moveFocus(FocusDirection.Down); true }
            Key.DirectionLeft, Key.DirectionRight -> {
                if (down) sideways?.invoke(event.key == Key.DirectionRight)
                sideways != null
            }
            else -> false
        }
    }
}

/** Up or down out of a row leads to something as wide as the screen, which is otherwise passed by for something narrower. */
fun Modifier.leadsTo(way: FocusDirection, to: FocusRequester) =
    focusProperties { onExit = { if (requestedFocusDirection == way) to.requestFocus() } }.focusGroup()

/** With a remote the keyboard opens only when a field is pressed, not whenever the focus passes over it. */
@Composable
fun Typing(modifier: Modifier = Modifier, field: @Composable (Modifier) -> Unit) {
    if (!byRemote) return field(modifier)
    var typing by remember { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    Box(modifier.focusProperties { canFocus = !typing }.clip(RoundedCornerShape(10.dp)).clickable { typing = true }) {
        var had by remember { mutableStateOf(false) }
        field(
            Modifier.focusRequester(focus).onFocusChanged {
                if (had && !it.hasFocus) typing = false
                had = it.hasFocus
            }.letsGo().focusProperties { canFocus = typing },
        )
    }
    LaunchedEffect(typing) { if (typing) runCatching { focus.requestFocus() } }
}
