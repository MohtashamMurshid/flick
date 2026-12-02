package org.flickplayer.android.playback

/** The part of a player a [SpeedHold] changes. */
interface HoldTarget {
    var speed: Float
    var playWhenReady: Boolean
}

/**
 * Touch and hold for a faster speed. [begin] remembers the speed and whether
 * the video was paused, then plays at [holdSpeed]: a paused video plays while
 * held. [end] puts back exactly what it changed, unless something else changed
 * it during the hold: a speed picked from the menu, or a pause, is kept.
 */
class SpeedHold(private val holdSpeed: Float = HOLD_SPEED) {
    private class Saved(val speed: Float, val playWhenReady: Boolean)

    private var saved: Saved? = null

    val active: Boolean
        get() = saved != null

    fun begin(target: HoldTarget) {
        if (saved != null) return
        saved = Saved(target.speed, target.playWhenReady)
        target.speed = holdSpeed
        target.playWhenReady = true
    }

    fun end(target: HoldTarget) {
        val saved = saved ?: return
        this.saved = null
        if (target.speed == holdSpeed) target.speed = saved.speed
        if (!saved.playWhenReady && target.playWhenReady) target.playWhenReady = false
    }

    companion object {
        const val HOLD_SPEED = 2f
    }
}

/** Where a seek by [deltaMs] from [positionMs] lands: not before the start, nor past [durationMs] when known. */
fun seekTarget(positionMs: Long, deltaMs: Long, durationMs: Long?): Long {
    val target = (positionMs.coerceAtLeast(0) + deltaMs).coerceAtLeast(0)
    return if (durationMs != null && durationMs > 0) target.coerceAtMost(durationMs) else target
}
