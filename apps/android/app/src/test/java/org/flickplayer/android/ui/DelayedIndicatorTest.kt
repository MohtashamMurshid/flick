package org.flickplayer.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DelayedIndicatorTest {
    private val indicator = DelayedIndicator()

    @Test
    fun matchesTheDesktopTiming() {
        assertEquals(300L, INDICATOR_DELAY_MS)
        assertEquals(400L, INDICATOR_MIN_SHOWN_MS)
    }

    @Test
    fun workUnder300MillisecondsShowsNothing() {
        assertFalse(indicator.update(busy = true, now = 1_000))
        assertEquals(1_300L, indicator.nextChange())
        assertFalse(indicator.update(busy = true, now = 1_299))
        assertFalse(indicator.update(busy = false, now = 1_299))
        assertNull(indicator.nextChange())
    }

    @Test
    fun showsAt300MillisecondsAndStaysAtLeast400() {
        indicator.update(busy = true, now = 0)
        assertTrue(indicator.update(busy = true, now = 300))
        assertNull(indicator.nextChange())
        // Done 50 ms after it appeared: it stays until 700.
        assertTrue(indicator.update(busy = false, now = 350))
        assertEquals(700L, indicator.nextChange())
        assertTrue(indicator.update(busy = false, now = 699))
        assertFalse(indicator.update(busy = false, now = 700))
        assertNull(indicator.nextChange())
    }

    @Test
    fun aLongWaitHidesAsSoonAsItEnds() {
        indicator.update(busy = true, now = 0)
        indicator.update(busy = true, now = 300)
        assertTrue(indicator.update(busy = true, now = 5_000))
        assertFalse(indicator.update(busy = false, now = 5_001))
    }

    @Test
    fun workResumingWhileShownKeepsItUp() {
        indicator.update(busy = true, now = 0)
        indicator.update(busy = true, now = 300)
        indicator.update(busy = false, now = 400)
        assertTrue(indicator.update(busy = true, now = 500))
        assertTrue(indicator.update(busy = true, now = 2_000))
        assertFalse(indicator.update(busy = false, now = 2_000))
    }

    @Test
    fun aNewWaitStartsItsOwnDelay() {
        indicator.update(busy = true, now = 0)
        indicator.update(busy = false, now = 100)
        assertFalse(indicator.update(busy = true, now = 1_000))
        assertFalse(indicator.update(busy = true, now = 1_299))
        assertTrue(indicator.update(busy = true, now = 1_300))
    }
}
