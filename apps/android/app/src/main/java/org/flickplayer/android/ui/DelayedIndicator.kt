package org.flickplayer.android.ui

import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay

/** A wait must last this long before its indicator shows, as the desktop app's `OPEN_DELAY`. */
const val INDICATOR_DELAY_MS = 300L

/** Once shown, an indicator stays at least this long, as the desktop app's `LOADING_MIN`. */
const val INDICATOR_MIN_SHOWN_MS = 400L

/**
 * Shows a loading indicator only once the work has lasted [showAfterMs], and
 * keeps it at least [minShownMs] once shown, so quick work shows nothing and
 * slow work doesn't flicker. Times are milliseconds on one clock.
 */
class DelayedIndicator(
    private val showAfterMs: Long = INDICATOR_DELAY_MS,
    private val minShownMs: Long = INDICATOR_MIN_SHOWN_MS,
) {
    /** When the current stretch of work began. */
    private var started: Long? = null

    /** When the indicator came up. */
    private var shown: Long? = null

    /** Feed the current state; returns whether to show the indicator. */
    fun update(busy: Boolean, now: Long): Boolean {
        if (busy) {
            val started = started ?: now.also { started = it }
            if (shown == null && now - started >= showAfterMs) shown = now
        } else {
            started = null
            shown?.let { if (now - it >= minShownMs) shown = null }
        }
        return shown != null
    }

    /** When [update] next changes its answer by time alone, or null if only a change in the work can. */
    fun nextChange(): Long? {
        val started = started
        val shown = shown
        return when {
            started != null && shown == null -> started + showAfterMs
            started == null && shown != null -> shown + minShownMs
            else -> null
        }
    }
}

/** Whether to show an indicator for [busy] work, with [DelayedIndicator]'s timing. */
@Composable
fun rememberDelayedVisibility(busy: Boolean, key: Any? = null): Boolean {
    val indicator = remember(key) { DelayedIndicator() }
    var visible by remember(key) { mutableStateOf(false) }
    LaunchedEffect(indicator, busy) {
        while (true) {
            val now = SystemClock.uptimeMillis()
            visible = indicator.update(busy, now)
            val next = indicator.nextChange() ?: break
            delay((next - now).coerceAtLeast(1))
        }
    }
    return visible
}
