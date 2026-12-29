package app.kplayer

import android.app.Activity
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.os.SystemClock
import android.view.Choreographer
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout

/** How fast the pointer goes, in dp for each second, after an arrow has been held for so long. */
fun pointerSpeed(held: Long) = 220f + 900f * (held / 900f).coerceIn(0f, 1f)

/**
 * A mouse for the pages of the sites, moved with the arrows of a remote. Without it the arrows go through
 * every link of a page, and never come out.
 */
class Pointer(private val activity: Activity) {
    private val density = activity.resources.displayMetrics.density
    private val arrow = Arrow(activity)
    private var target: View? = null
    /** Inside the target. */
    private var x = 0f
    private var y = 0f
    private val held = mutableSetOf<Int>()
    private var since = 0L
    private var before = 0L
    private var ticking = false
    private val hide = Runnable { arrow.visibility = View.GONE }
    val visible get() = arrow.visibility == View.VISIBLE

    private val tick = object : Choreographer.FrameCallback {
        override fun doFrame(nanos: Long) {
            if (held.isEmpty() || target?.isAttachedToWindow != true) {
                ticking = false
                return
            }
            val now = SystemClock.uptimeMillis()
            move(pointerSpeed(now - since) * density * (now - before).coerceAtMost(50) / 1000)
            before = now
            Choreographer.getInstance().postFrameCallback(this)
        }
    }

    /** `edge`: an arrow was pressed again where the page ends, at the left or at the top. Says whether that led out. */
    fun key(event: KeyEvent, on: View, edge: (Int) -> Boolean): Boolean {
        val down = event.action == KeyEvent.ACTION_DOWN
        when (event.keyCode) {
            KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN -> {
                if (!down) {
                    held -= event.keyCode
                    return true
                }
                if (event.repeatCount > 0) return true
                aim(on)
                val out = event.keyCode == KeyEvent.KEYCODE_DPAD_LEFT && x <= 0 || event.keyCode == KeyEvent.KEYCODE_DPAD_UP && y <= 0
                if (out && edge(event.keyCode)) return true
                held += event.keyCode
                since = SystemClock.uptimeMillis()
                before = since
                move(8 * density)
                if (!ticking) {
                    ticking = true
                    Choreographer.getInstance().postFrameCallback(tick)
                }
            }
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> if (down && event.repeatCount == 0) {
                aim(on)
                show()
                press(on)
            }
            else -> return false
        }
        return true
    }

    /** Lets go of every arrow, and is no longer seen. */
    fun rest() {
        held.clear()
        arrow.removeCallbacks(hide)
        arrow.visibility = View.GONE
    }

    /** Where it is, as parts of the width and the height. */
    fun place(on: View) = x / on.width.coerceAtLeast(1) to y / on.height.coerceAtLeast(1)

    private fun aim(on: View) {
        if (target !== on) {
            // Until it has a size there is no middle.
            if (on.width > 0) target = on
            x = on.width / 2f
            y = on.height / 2f
        }
        x = x.coerceIn(0f, (on.width - 1f).coerceAtLeast(0f))
        y = y.coerceIn(0f, (on.height - 1f).coerceAtLeast(0f))
    }

    private fun move(by: Float) {
        val on = target ?: return
        val (right, below) = on.width - 1f to on.height - 1f
        if (right <= 0 || below <= 0) return
        if (KeyEvent.KEYCODE_DPAD_LEFT in held) x -= by
        if (KeyEvent.KEYCODE_DPAD_RIGHT in held) x += by
        if (KeyEvent.KEYCODE_DPAD_UP in held) y -= by
        if (KeyEvent.KEYCODE_DPAD_DOWN in held) y += by
        // What it cannot go, the page goes.
        val over = if (y < 0) y else if (y > below) y - below else 0f
        x = x.coerceIn(0f, right)
        y = y.coerceIn(0f, below)
        show()
        send(on, MotionEvent.ACTION_HOVER_MOVE, InputDevice.SOURCE_MOUSE)
        if (over != 0f) send(on, MotionEvent.ACTION_SCROLL, InputDevice.SOURCE_MOUSE, -over / (64 * density))
    }

    private fun press(on: View) {
        val at = SystemClock.uptimeMillis()
        send(on, MotionEvent.ACTION_DOWN, InputDevice.SOURCE_TOUCHSCREEN, since = at)
        val (px, py) = x to y
        on.postDelayed({ send(on, MotionEvent.ACTION_UP, InputDevice.SOURCE_TOUCHSCREEN, since = at, px = px, py = py) }, 60)
    }

    private fun send(on: View, action: Int, source: Int, wheel: Float = 0f, since: Long = SystemClock.uptimeMillis(), px: Float = x, py: Float = y) {
        val finger = source == InputDevice.SOURCE_TOUCHSCREEN
        val who = arrayOf(MotionEvent.PointerProperties().apply {
            id = 0
            toolType = if (finger) MotionEvent.TOOL_TYPE_FINGER else MotionEvent.TOOL_TYPE_MOUSE
        })
        val where = arrayOf(MotionEvent.PointerCoords().apply {
            x = px
            y = py
            pressure = if (finger) 1f else 0f
            size = 1f
            setAxisValue(MotionEvent.AXIS_VSCROLL, wheel)
        })
        val event = MotionEvent.obtain(since, SystemClock.uptimeMillis(), action, 1, who, where, 0, 0, 1f, 1f, 0, 0, source, 0)
        if (finger) on.dispatchTouchEvent(event) else on.dispatchGenericMotionEvent(event)
        event.recycle()
    }

    private fun show() {
        val on = target ?: return
        val window = activity.window.decorView as ViewGroup
        if (arrow.parent == null) window.addView(arrow, FrameLayout.LayoutParams((26 * density).toInt(), (34 * density).toInt()))
        // A video that fills the screen comes later than the arrow.
        if (window.getChildAt(window.childCount - 1) !== arrow) arrow.bringToFront()
        val (mine, its) = IntArray(2) to IntArray(2)
        window.getLocationInWindow(mine)
        on.getLocationInWindow(its)
        arrow.translationX = its[0] - mine[0] + x
        arrow.translationY = its[1] - mine[1] + y
        arrow.visibility = View.VISIBLE
        arrow.removeCallbacks(hide)
        arrow.postDelayed(hide, 4000)
    }

    private class Arrow(context: Context) : View(context) {
        private val shape = Path()
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

        init {
            visibility = GONE
            isFocusable = false
            importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
            shape.reset()
            // The tip is at the corner, where it presses.
            for ((i, at) in listOf(0.04f to 0.03f, 0.04f to 0.80f, 0.30f to 0.62f, 0.48f to 0.96f, 0.68f to 0.88f, 0.50f to 0.56f, 0.86f to 0.56f).withIndex()) {
                if (i == 0) shape.moveTo(at.first * w, at.second * h) else shape.lineTo(at.first * w, at.second * h)
            }
            shape.close()
        }

        override fun onDraw(canvas: Canvas) {
            paint.style = Paint.Style.FILL
            paint.color = Color.WHITE
            canvas.drawPath(shape, paint)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = width * 0.07f
            paint.color = Color.BLACK
            canvas.drawPath(shape, paint)
        }
    }
}
