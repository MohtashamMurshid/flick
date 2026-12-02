package org.flickplayer.android.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.os.SystemClock
import android.util.AttributeSet
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.widget.FrameLayout
import android.widget.ProgressBar
import androidx.annotation.OptIn
import androidx.core.view.ViewCompat
import androidx.media3.common.util.UnstableApi
import androidx.media3.ui.PlayerView
import org.flickplayer.android.R
import org.flickplayer.android.playback.PlaybackSession
import kotlin.math.hypot

/**
 * Media3's PlayerView with YouTube-style touch gestures from [PlayerGestures]:
 * double-tap a side to seek, and touch and hold for 2×. A tap still shows or
 * hides the controls. Only touches that no control takes reach
 * [onTouchEvent], so the controls' buttons and time bar work as before.
 *
 * Accessibility services click the view through [performClick] as before, and
 * get custom actions to seek back and forward. The buffering spinner is
 * Flick's own, in the overlay frame under the controls, so its timing can
 * follow [DelayedIndicator] rather than Media3's, which shows at once.
 */
@OptIn(UnstableApi::class)
class FlickPlayerView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : PlayerView(context, attrs) {
    /** What the gestures do; set by the player screen. */
    interface Actions {
        fun canSeek(): Boolean
        fun canHold(): Boolean

        /** [steps] counts the run so far; [x] and [y] are where the tap was, or null without one. */
        fun seek(side: SeekSide, steps: Int, x: Float?, y: Float?)
        fun seekEnded()

        /** Returns whether the hold began; it can't at the end of the video. */
        fun holdStarted(): Boolean
        fun holdEnded()
    }

    var actions: Actions? = null

    /** Off in Picture in Picture and while an error shows: touches then work as in PlayerView. */
    var gesturesEnabled = false
        set(value) {
            if (field == value) return
            field = value
            if (!value) {
                gestures.reset()
                schedule()
            }
        }

    /** Shown by the player screen once buffering has lasted a moment. */
    val bufferingIndicator = ProgressBar(context).apply {
        isIndeterminate = true
        indeterminateTintList = ColorStateList.valueOf(Color.WHITE)
        visibility = View.GONE
    }

    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
    private var downX = 0f
    private var downY = 0f
    private var tapX: Float? = null
    private var tapY: Float? = null

    private val gestures = PlayerGestures(
        doubleTapTimeoutMs = ViewConfiguration.getDoubleTapTimeout().toLong(),
        longPressTimeoutMs = ViewConfiguration.getLongPressTimeout().toLong(),
        listener = object : PlayerGestures.Listener {
            override fun onTap() {
                performClick()
            }

            override fun onSeek(side: SeekSide, steps: Int) {
                actions?.seek(side, steps, tapX, tapY)
            }

            override fun onSeekEnd() {
                actions?.seekEnded()
            }

            override fun onHoldStart() {
                if (actions?.holdStarted() == true) performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            }

            override fun onHoldEnd() {
                actions?.holdEnded()
            }
        },
    )

    private val tick = Runnable {
        gestures.tick(SystemClock.uptimeMillis())
        schedule()
    }

    init {
        setShowBuffering(PlayerView.SHOW_BUFFERING_NEVER)
        overlayFrameLayout?.addView(
            bufferingIndicator,
            FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.CENTER),
        )
        val step = (PlaybackSession.SEEK_STEP_MS / 1000).toInt()
        ViewCompat.addAccessibilityAction(this, resources.getQuantityString(R.plurals.seek_back_seconds, step, step)) { _, _ ->
            accessibilitySeek(SeekSide.BACK)
        }
        ViewCompat.addAccessibilityAction(this, resources.getQuantityString(R.plurals.seek_forward_seconds, step, step)) { _, _ ->
            accessibilitySeek(SeekSide.FORWARD)
        }
    }

    // A tap does reach performClick, through PlayerGestures.Listener.onTap: at once in the
    // middle, or after the double-tap timeout on a side, which lint can't follow.
    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!gesturesEnabled || player == null) return super.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.x
                downY = event.y
                val actions = actions
                val zone = TapZone.of(event.x, width.toFloat())
                // Seeking and holding need an open video; until then every touch is a tap.
                gestures.down(zone, event.eventTime, actions != null && (actions.canSeek() || actions.canHold()))
            }
            MotionEvent.ACTION_POINTER_DOWN -> gestures.moved()
            MotionEvent.ACTION_MOVE -> if (hypot(event.x - downX, event.y - downY) > touchSlop) gestures.moved()
            MotionEvent.ACTION_UP -> {
                tapX = downX
                tapY = downY
                gestures.up(event.eventTime)
            }
            MotionEvent.ACTION_CANCEL -> gestures.cancel()
        }
        schedule()
        return true
    }

    // PlayerView shows or hides the controls here; gestures call it for a tap, as do accessibility services.
    override fun performClick(): Boolean = super.performClick()

    override fun onDetachedFromWindow() {
        gestures.reset()
        removeCallbacks(tick)
        super.onDetachedFromWindow()
    }

    private fun accessibilitySeek(side: SeekSide): Boolean {
        val actions = actions ?: return false
        if (!gesturesEnabled || !actions.canSeek()) return false
        tapX = null
        tapY = null
        gestures.seek(side, SystemClock.uptimeMillis())
        schedule()
        return true
    }

    private fun schedule() {
        removeCallbacks(tick)
        val next = gestures.nextDeadline() ?: return
        postDelayed(tick, (next - SystemClock.uptimeMillis()).coerceAtLeast(0))
    }
}
