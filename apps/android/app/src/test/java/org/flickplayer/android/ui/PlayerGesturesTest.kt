package org.flickplayer.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerGesturesTest {
    private val events = mutableListOf<String>()
    private val gestures = PlayerGestures(
        doubleTapTimeoutMs = 300,
        longPressTimeoutMs = 400,
        seekWindowMs = 750,
        listener = object : PlayerGestures.Listener {
            override fun onTap() {
                events += "tap"
            }

            override fun onSeek(side: SeekSide, steps: Int) {
                events += "seek ${side.name.lowercase()} $steps"
            }

            override fun onSeekEnd() {
                events += "seek end"
            }

            override fun onHoldStart() {
                events += "hold"
            }

            override fun onHoldEnd() {
                events += "release"
            }
        },
    )

    private fun tap(zone: TapZone, at: Long, gestures: Boolean = true) {
        this.gestures.down(zone, at, gestures)
        this.gestures.up(at + 60)
    }

    /** Runs every deadline up to [now], as the view's handler would. */
    private fun advance(now: Long) {
        while (true) {
            val next = gestures.nextDeadline() ?: return
            if (next > now) return
            gestures.tick(next)
        }
    }

    @Test
    fun theOuterFortyPercentOfEachSideSeeks() {
        assertEquals(TapZone.BACK, TapZone.of(0f, 1000f))
        assertEquals(TapZone.BACK, TapZone.of(399f, 1000f))
        assertEquals(TapZone.CENTER, TapZone.of(400f, 1000f))
        assertEquals(TapZone.CENTER, TapZone.of(600f, 1000f))
        assertEquals(TapZone.FORWARD, TapZone.of(601f, 1000f))
        assertEquals(TapZone.FORWARD, TapZone.of(1000f, 1000f))
        assertEquals(TapZone.CENTER, TapZone.of(10f, 0f))
    }

    @Test
    fun aTapInTheMiddleTogglesTheControlsAtOnce() {
        tap(TapZone.CENTER, 0)
        assertEquals(listOf("tap"), events)
        assertNull(gestures.nextDeadline())
    }

    @Test
    fun aTapOnASideWaitsForASecondTapBeforeToggling() {
        tap(TapZone.FORWARD, 0)
        assertEquals(emptyList<String>(), events)
        assertEquals(360L, gestures.nextDeadline())
        advance(359)
        assertEquals(emptyList<String>(), events)
        advance(360)
        assertEquals(listOf("tap"), events)
        assertNull(gestures.nextDeadline())
    }

    @Test
    fun aDoubleTapOnASideSeeksWithoutTogglingTheControls() {
        tap(TapZone.BACK, 0)
        tap(TapZone.BACK, 200)
        assertEquals(listOf("seek back 1"), events)
        advance(2_000)
        assertEquals(listOf("seek back 1", "seek end"), events)
    }

    @Test
    fun moreTapsWhileTheIndicatorIsUpEachAddAStepAtOnce() {
        tap(TapZone.FORWARD, 0)
        tap(TapZone.FORWARD, 200) // Lifts at 260: the run lasts until 1010.
        tap(TapZone.FORWARD, 700) // Lifts at 760: now until 1510.
        tap(TapZone.FORWARD, 1_300) // Lifts at 1360: now until 2110.
        assertEquals(listOf("seek forward 1", "seek forward 2", "seek forward 3"), events)
        advance(2_109)
        assertEquals(3, events.size)
        advance(2_110)
        assertEquals("seek end", events.last())
    }

    @Test
    fun aTapAfterTheRunEndsStartsOver() {
        tap(TapZone.FORWARD, 0)
        tap(TapZone.FORWARD, 200)
        advance(1_010)
        assertEquals(listOf("seek forward 1", "seek end"), events)
        tap(TapZone.FORWARD, 1_100)
        assertEquals(listOf("seek forward 1", "seek end"), events)
        advance(1_460)
        assertEquals(listOf("seek forward 1", "seek end", "tap"), events)
    }

    @Test
    fun theOtherSideDuringARunStartsARunThatWay() {
        tap(TapZone.FORWARD, 0)
        tap(TapZone.FORWARD, 200)
        tap(TapZone.BACK, 500)
        assertEquals(listOf("seek forward 1", "seek back 1"), events)
        tap(TapZone.BACK, 800)
        assertEquals(listOf("seek forward 1", "seek back 1", "seek back 2"), events)
    }

    @Test
    fun tapsInTheMiddleAreIgnoredDuringARun() {
        tap(TapZone.BACK, 0)
        tap(TapZone.BACK, 200)
        tap(TapZone.CENTER, 400)
        tap(TapZone.BACK, 600)
        assertEquals(listOf("seek back 1", "seek back 2"), events)
    }

    @Test
    fun twoTapsOnDifferentSidesAreTwoTaps() {
        tap(TapZone.BACK, 0)
        tap(TapZone.FORWARD, 150)
        assertEquals(listOf("tap"), events)
        advance(1_000)
        assertEquals(listOf("tap", "tap"), events)
    }

    @Test
    fun aDoubleTapInTheMiddleDoesNothingNew() {
        tap(TapZone.CENTER, 0)
        tap(TapZone.CENTER, 150)
        assertEquals(listOf("tap", "tap"), events)
        assertNull(gestures.nextDeadline())
    }

    @Test
    fun aSecondTapTooLateIsItsOwnTap() {
        tap(TapZone.BACK, 0)
        advance(360)
        tap(TapZone.BACK, 400)
        advance(2_000)
        assertEquals(listOf("tap", "tap"), events)
    }

    @Test
    fun holdingStartsAndEndsTheHoldWithoutATap() {
        gestures.down(TapZone.CENTER, 0, gestures = true)
        assertEquals(400L, gestures.nextDeadline())
        advance(399)
        assertFalse(gestures.holding)
        advance(400)
        assertTrue(gestures.holding)
        assertNull(gestures.nextDeadline())
        gestures.moved() // Sliding the held finger keeps the hold.
        gestures.up(3_000)
        assertEquals(listOf("hold", "release"), events)
        assertFalse(gestures.holding)
    }

    @Test
    fun aCancelledTouchEndsTheHold() {
        gestures.down(TapZone.FORWARD, 0, gestures = true)
        advance(500)
        gestures.cancel()
        assertEquals(listOf("hold", "release"), events)
        advance(5_000)
        assertEquals(listOf("hold", "release"), events)
    }

    @Test
    fun holdingAfterATapDropsTheTapAndEndsARun() {
        tap(TapZone.BACK, 0)
        gestures.down(TapZone.BACK, 200, gestures = true)
        advance(600)
        gestures.up(900)
        assertEquals(listOf("hold", "release"), events)

        events.clear()
        tap(TapZone.FORWARD, 1_000)
        tap(TapZone.FORWARD, 1_200)
        gestures.down(TapZone.FORWARD, 1_400, gestures = true)
        advance(1_800)
        gestures.up(2_000)
        assertEquals(listOf("seek forward 1", "seek end", "hold", "release"), events)
    }

    @Test
    fun aTouchThatMovesIsAPlainTapAndNeverAHold() {
        gestures.down(TapZone.BACK, 0, gestures = true)
        gestures.moved()
        assertNull(gestures.nextDeadline())
        advance(1_000)
        gestures.up(1_000)
        assertEquals(listOf("tap"), events)
    }

    @Test
    fun withoutGesturesEveryTouchIsAPlainTap() {
        gestures.down(TapZone.FORWARD, 0, gestures = false)
        assertNull(gestures.nextDeadline())
        advance(1_000)
        gestures.up(1_000)
        tap(TapZone.FORWARD, 1_100, gestures = false)
        assertEquals(listOf("tap", "tap"), events)
    }

    @Test
    fun resetEndsAHoldAndARun() {
        tap(TapZone.BACK, 0)
        tap(TapZone.BACK, 200)
        gestures.reset()
        assertEquals(listOf("seek back 1", "seek end"), events)

        events.clear()
        gestures.down(TapZone.CENTER, 1_000, gestures = true)
        advance(1_400)
        gestures.reset()
        assertEquals(listOf("hold", "release"), events)
        gestures.up(1_500) // The touch was forgotten: its end does nothing.
        assertEquals(listOf("hold", "release"), events)
        assertNull(gestures.nextDeadline())
    }

    @Test
    fun aLostTouchEndNeverLeavesAHoldRunning() {
        gestures.down(TapZone.CENTER, 0, gestures = true)
        advance(400)
        gestures.down(TapZone.CENTER, 1_000, gestures = true)
        assertEquals(listOf("hold", "release"), events)
    }

    @Test
    fun accessibilitySeeksJoinARun() {
        gestures.seek(SeekSide.FORWARD, 0)
        gestures.seek(SeekSide.FORWARD, 300)
        gestures.seek(SeekSide.BACK, 600)
        advance(1_349)
        assertEquals(listOf("seek forward 1", "seek forward 2", "seek back 1"), events)
        advance(1_350)
        assertEquals("seek end", events.last())
    }
}
