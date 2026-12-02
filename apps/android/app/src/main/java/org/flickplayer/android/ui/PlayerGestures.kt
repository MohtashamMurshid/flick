package org.flickplayer.android.ui

/** Which way a double-tap seeks. */
enum class SeekSide { BACK, FORWARD }

/**
 * Where a tap lands across the video. The outer [SIDE_FRACTION] on each side
 * seeks; the middle only shows or hides the controls. Left is always back,
 * as on Media3's own controls, which stay left to right in every language.
 */
enum class TapZone(val side: SeekSide?) {
    BACK(SeekSide.BACK),
    CENTER(null),
    FORWARD(SeekSide.FORWARD),
    ;

    companion object {
        const val SIDE_FRACTION = 0.4f

        fun of(x: Float, width: Float): TapZone = when {
            width <= 0f -> CENTER
            x < width * SIDE_FRACTION -> BACK
            x > width * (1 - SIDE_FRACTION) -> FORWARD
            else -> CENTER
        }
    }
}

/**
 * Turns touches on the video into YouTube-style gestures, apart from any
 * Android type so it can be tested with plain timestamps.
 *
 * - A tap shows or hides the controls. A tap on a side waits
 *   [doubleTapTimeoutMs] for a second one first; a tap in the middle
 *   answers at once, since a double-tap there does nothing more.
 * - A second tap on the same side seeks one step that way and starts a run.
 *   While the run lasts, [seekWindowMs] after its last tap, every further
 *   tap on that side adds a step at once, and a tap on the other side starts
 *   a run that way. Taps in the middle are ignored during a run.
 * - Holding still for [longPressTimeoutMs] starts a hold, which lasts until
 *   the finger lifts or the touch is cancelled.
 * - A touch that moves, or gains a second finger, is a plain tap when it
 *   lifts, as it was before these gestures, and never a hold.
 *
 * Feed it [down], [moved], [up], and [cancel] from touch events, and call
 * [tick] at [nextDeadline]. Times are milliseconds on one clock.
 */
class PlayerGestures(
    private val doubleTapTimeoutMs: Long,
    private val longPressTimeoutMs: Long,
    private val seekWindowMs: Long = SEEK_WINDOW_MS,
    private val listener: Listener,
) {
    interface Listener {
        /** Show or hide the controls. */
        fun onTap()

        /** Seek one step toward [side]; [steps] counts the run so far. */
        fun onSeek(side: SeekSide, steps: Int)

        /** The run is over; hide its indicator. */
        fun onSeekEnd()
        fun onHoldStart()
        fun onHoldEnd()
    }

    private class Touch(val zone: TapZone, val at: Long, val gestures: Boolean) {
        var moved = false
    }

    private class Pending(val zone: TapZone, val upAt: Long)

    private class Run(val side: SeekSide, var steps: Int, var lastTapAt: Long)

    private var touch: Touch? = null
    private var pending: Pending? = null
    private var run: Run? = null

    /** True between [Listener.onHoldStart] and [Listener.onHoldEnd]. */
    var holding = false
        private set

    /**
     * A finger touches down. [gestures] is false when seeking and holding are
     * unavailable, such as while the video opens: the touch is then a plain tap.
     */
    fun down(zone: TapZone, now: Long, gestures: Boolean) {
        // A hold always ends with its touch; never leave one running if that end was lost.
        if (holding) endHold()
        if (!gestures) {
            flushPending()
            endRun()
        }
        touch = Touch(zone, now, gestures)
    }

    /** The finger moved past the touch slop, or a second finger came down. */
    fun moved() {
        touch?.moved = true
    }

    fun up(now: Long) {
        val touch = touch ?: return
        this.touch = null
        if (holding) {
            endHold()
            return
        }
        if (touch.moved || !touch.gestures) {
            flushPending()
            listener.onTap()
            return
        }
        val zone = touch.zone
        val side = zone.side
        run?.let { run ->
            if (touch.at - run.lastTapAt <= seekWindowMs) {
                when (side) {
                    null -> Unit
                    run.side -> step(run, now)
                    else -> startRun(side, now)
                }
                return
            }
            endRun()
        }
        val pending = pending
        if (pending != null && side != null && pending.zone == zone && touch.at - pending.upAt <= doubleTapTimeoutMs) {
            this.pending = null
            startRun(side, now)
            return
        }
        flushPending()
        if (side == null) listener.onTap() else this.pending = Pending(zone, now)
    }

    /** The system took the touch away, as when a parent intercepts it. */
    fun cancel() {
        touch = null
        if (holding) endHold()
    }

    /** Forget everything at once, ending a hold or run: for Picture in Picture or teardown. */
    fun reset() {
        touch = null
        pending = null
        if (holding) endHold()
        endRun()
    }

    /** A seek that didn't come from a tap, such as an accessibility action: joins or starts a run. */
    fun seek(side: SeekSide, now: Long) {
        flushPending()
        val run = run
        if (run != null && run.side == side) step(run, now) else startRun(side, now)
    }

    fun tick(now: Long) {
        val touch = touch
        if (touch != null) {
            if (touch.gestures && !touch.moved && !holding && now >= touch.at + longPressTimeoutMs) {
                pending = null
                endRun()
                holding = true
                listener.onHoldStart()
            }
            return
        }
        pending?.let { if (now >= it.upAt + doubleTapTimeoutMs) flushPending() }
        run?.let { if (now >= it.lastTapAt + seekWindowMs) endRun() }
    }

    /** When [tick] next has something to do, or null when nothing is waiting. */
    fun nextDeadline(): Long? {
        val touch = touch
        if (touch != null) {
            return if (touch.gestures && !touch.moved && !holding) touch.at + longPressTimeoutMs else null
        }
        return listOfNotNull(pending?.let { it.upAt + doubleTapTimeoutMs }, run?.let { it.lastTapAt + seekWindowMs }).minOrNull()
    }

    private fun startRun(side: SeekSide, now: Long) {
        val run = Run(side, 0, now)
        this.run = run
        step(run, now)
    }

    private fun step(run: Run, now: Long) {
        run.steps += 1
        run.lastTapAt = now
        listener.onSeek(run.side, run.steps)
    }

    private fun endRun() {
        if (run != null) {
            run = null
            listener.onSeekEnd()
        }
    }

    private fun flushPending() {
        if (pending != null) {
            pending = null
            listener.onTap()
        }
    }

    private fun endHold() {
        holding = false
        listener.onHoldEnd()
    }

    companion object {
        /** How long after a seek tap more taps keep adding to it. */
        const val SEEK_WINDOW_MS = 750L
    }
}
