package org.flickplayer.android.playback

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SpeedHoldTest {
    private class FakePlayer(override var speed: Float, override var playWhenReady: Boolean) : HoldTarget

    private val hold = SpeedHold()

    @Test
    fun playsAtTwiceTheSpeedAndPutsTheExactSpeedBack() {
        val player = FakePlayer(speed = 1.25f, playWhenReady = true)
        hold.begin(player)
        assertTrue(hold.active)
        assertEquals(2f, player.speed)
        assertTrue(player.playWhenReady)
        hold.end(player)
        assertFalse(hold.active)
        assertEquals(1.25f, player.speed)
        assertTrue(player.playWhenReady)
    }

    @Test
    fun aPausedVideoPlaysWhileHeldAndPausesAfter() {
        val player = FakePlayer(speed = 1f, playWhenReady = false)
        hold.begin(player)
        assertEquals(2f, player.speed)
        assertTrue(player.playWhenReady)
        hold.end(player)
        assertEquals(1f, player.speed)
        assertFalse(player.playWhenReady)
    }

    @Test
    fun aSpeedPickedDuringTheHoldIsKept() {
        val player = FakePlayer(speed = 1f, playWhenReady = true)
        hold.begin(player)
        player.speed = 1.5f
        hold.end(player)
        assertEquals(1.5f, player.speed)
    }

    @Test
    fun aPauseDuringTheHoldIsKept() {
        val player = FakePlayer(speed = 0.75f, playWhenReady = true)
        hold.begin(player)
        player.playWhenReady = false
        hold.end(player)
        assertEquals(0.75f, player.speed)
        assertFalse(player.playWhenReady)
    }

    @Test
    fun aSecondBeginKeepsTheFirstSpeed() {
        val player = FakePlayer(speed = 0.5f, playWhenReady = true)
        hold.begin(player)
        hold.begin(player)
        hold.end(player)
        assertEquals(0.5f, player.speed)
    }

    @Test
    fun endWithoutBeginChangesNothing() {
        val player = FakePlayer(speed = 2f, playWhenReady = false)
        hold.end(player)
        assertEquals(2f, player.speed)
        assertFalse(player.playWhenReady)
    }

    @Test
    fun seeksStayBetweenTheStartAndTheEnd() {
        assertEquals(15_000L, seekTarget(5_000, 10_000, 60_000))
        assertEquals(0L, seekTarget(4_000, -10_000, 60_000))
        assertEquals(60_000L, seekTarget(55_000, 10_000, 60_000))
        assertEquals(60_000L, seekTarget(60_000, 10_000, 60_000))
        assertEquals(50_000L, seekTarget(60_000, -10_000, 60_000))
        // Unknown duration: only the start bounds it.
        assertEquals(1_010_000L, seekTarget(1_000_000, 10_000, null))
        assertEquals(10_000L, seekTarget(-1, 10_000, null))
    }
}
