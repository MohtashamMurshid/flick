package org.flickplayer.android

import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import androidx.lifecycle.ViewModelProvider
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import org.flickplayer.android.playback.PlaybackSession
import org.flickplayer.android.ui.FlickPlayerView
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Double-tap seeking, touch and hold for 2×, and the accessibility seek
 * actions on the real player. Pass `-e flickVideo URI` for a video of at least
 * a minute that the shell can grant, such as the MediaStore URI of a file
 * pushed to /sdcard/Movies. The test opens it with `am start` and plays muted.
 *
 * Touches are injected with exact times through UiAutomation, and the video is
 * paused at 30 s first, so seeks land on exact positions. There is no Compose
 * test rule: it would drive the app's frame clock, and these gestures depend
 * on real time. Indicators are found through the accessibility tree.
 */
@RunWith(AndroidJUnit4::class)
class GestureTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val automation = instrumentation.uiAutomation
    private val video = InstrumentationRegistry.getArguments().getString("flickVideo")
    private var activity: MainActivity? = null

    @Before
    fun open() {
        assumeTrue("Pass flickVideo", video != null)
        val earlier = read { resumed().toSet() }
        automation.executeShellCommand(
            "am start -W --activity-clear-task -a android.intent.action.VIEW -d $video -t video/mp4 " +
                "--grant-read-uri-permission --ez org.flickplayer.android.TEST_MUTED true " +
                "-n org.flickplayer.android/.MainActivity",
        ).close()
        waitFor(10_000) {
            resumed().firstOrNull { it !in earlier && !it.isFinishing }?.also { activity = it } != null
        }
        waitFor(30_000) { session()?.canSeek == true }
        main {
            player.pause()
            player.seekTo(30_000)
        }
        waitFor(10_000) { player.playbackState == Player.STATE_READY && player.currentPosition == 30_000L }
        // Paused, the controls stay up until tapped away.
        waitFor(5_000) { findView()?.isControllerFullyVisible == true }
    }

    @After
    fun close() {
        val activity = activity ?: return
        main { activity.finishAndRemoveTask() }
        waitFor(10_000) { activity.isDestroyed }
    }

    @Test
    fun doubleTapSeeksAndEachMoreTapAddsTenSeconds() {
        doubleTap(RIGHT)
        assertEquals(40_000L, read { player.currentPosition })
        waitForNode("Forward 10 seconds")
        tap(RIGHT)
        assertEquals(50_000L, read { player.currentPosition })
        waitForNode("Forward 20 seconds")
        tap(RIGHT)
        assertEquals(60_000L, read { player.currentPosition })
        waitForNode("Forward 30 seconds")
        // The run ends and its indicator goes; the controls never toggled, and it stays paused.
        waitForNode("Forward 30 seconds", present = false, timeoutMs = 3_000)
        assertTrue(read { view.isControllerFullyVisible })
        assertFalse(read { player.playWhenReady })

        doubleTap(LEFT)
        assertEquals(50_000L, read { player.currentPosition })
        waitForNode("Back 10 seconds")
        // The other side during a run starts a run that way.
        tap(RIGHT)
        assertEquals(60_000L, read { player.currentPosition })
    }

    @Test
    fun seeksStopAtTheStartAndTheEnd() {
        main { player.seekTo(4_000) }
        waitFor(5_000) { player.playbackState == Player.STATE_READY }
        doubleTap(LEFT)
        assertEquals(0L, read { player.currentPosition })

        val duration = read { player.duration }
        main { player.seekTo(duration - 3_000) }
        waitFor(5_000) { player.playbackState == Player.STATE_READY }
        doubleTap(RIGHT)
        Thread.sleep(1_000)
        // ExoPlayer keeps a seek to the very end a millisecond short of it.
        assertTrue(read { player.currentPosition } in duration - 1..duration)
    }

    @Test
    fun aTapStillShowsAndHidesTheControls() {
        // A side waits for a possible second tap before hiding them.
        tap(RIGHT)
        assertTrue(read { view.isControllerFullyVisible })
        waitFor(2_000) { !view.isControllerFullyVisible }
        // The middle doesn't wait, though the controls still animate.
        tap(MIDDLE)
        waitFor(1_000) { view.isControllerFullyVisible }
        tap(MIDDLE)
        waitFor(1_000) { !view.isControllerFullyVisible }
        // A double-tap in the middle doesn't seek.
        doubleTap(MIDDLE)
        Thread.sleep(1_000)
        assertEquals(30_000L, read { player.currentPosition })
    }

    @Test
    fun holdingPlaysTwiceAsFastAndPutsTheChosenSpeedBack() {
        main { player.setPlaybackSpeed(1.25f) }
        val down = touch(MotionEvent.ACTION_DOWN, MIDDLE, SystemClock.uptimeMillis())
        try {
            checkHeldAtTwiceTheSpeed()
        } finally {
            touch(MotionEvent.ACTION_UP, MIDDLE, down)
        }
        assertEquals(1.25f, read { player.playbackParameters.speed })
        assertFalse("It pauses again on release", read { player.playWhenReady })
        assertFalse(read { session()!!.speedHeld })
        waitForNode("Playing at double speed", present = false)
        assertTrue("It played while held", read { player.currentPosition } > 31_000L)
    }

    @Test
    fun accessibilityActionsSeekTenSeconds() {
        val node = checkNotNull(findNode { node -> node.actionList.any { it.label == "Forward 10 seconds" } }) {
            "No node offers Forward 10 seconds"
        }
        val forward = node.actionList.first { it.label == "Forward 10 seconds" }
        val back = node.actionList.first { it.label == "Back 10 seconds" }
        assertTrue(node.performAction(forward.id))
        waitFor(2_000) { player.currentPosition == 40_000L }
        assertTrue(node.performAction(back.id))
        assertTrue(node.performAction(back.id))
        waitFor(2_000) { player.currentPosition == 20_000L }
        waitForNode("Back 20 seconds")
    }

    private fun checkHeldAtTwiceTheSpeed() {
        Thread.sleep(800)
        instrumentation.waitForIdleSync()
        assertEquals(2f, read { player.playbackParameters.speed })
        assertTrue("A paused video plays while held", read { player.playWhenReady })
        assertTrue(read { session()!!.speedHeld })
        assertFalse("The controls step aside", read { view.isControllerFullyVisible })
        waitForNode("Playing at double speed")
        Thread.sleep(1_000)
    }

    private val player: ExoPlayer
        get() = checkNotNull(session()).player

    private val view: FlickPlayerView
        get() = checkNotNull(findView())

    private fun resumed(): List<MainActivity> =
        ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(Stage.RESUMED).filterIsInstance<MainActivity>()

    private fun session(): PlaybackSession? = activity?.let { ViewModelProvider(it)[FlickViewModel::class.java].playback }

    private fun findView(): FlickPlayerView? = activity?.window?.decorView?.let(::findView)

    private fun findView(view: View): FlickPlayerView? = when (view) {
        is FlickPlayerView -> view
        is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { findView(view.getChildAt(it)) }
        else -> null
    }

    private fun findNode(match: (AccessibilityNodeInfo) -> Boolean): AccessibilityNodeInfo? {
        fun search(node: AccessibilityNodeInfo?): AccessibilityNodeInfo? {
            node ?: return null
            if (match(node)) return node
            return (0 until node.childCount).firstNotNullOfOrNull { search(node.getChild(it)) }
        }
        // UiAutomation's node cache kept an indicator's old text after it changed.
        automation.clearCache()
        return search(automation.rootInActiveWindow)
    }

    /** Waits for a node described as [description] to appear, or with [present] false, to go. */
    private fun waitForNode(description: String, present: Boolean = true, timeoutMs: Long = 2_000) {
        val end = SystemClock.uptimeMillis() + timeoutMs
        while ((findNode { it.contentDescription?.toString() == description } != null) != present) {
            if (SystemClock.uptimeMillis() >= end) {
                throw AssertionError("\"$description\" ${if (present) "never appeared" else "never went"}")
            }
            Thread.sleep(50)
        }
    }

    /** A 40 ms tap, by event times: the up follows the down at once, so a busy main thread can't stretch it into a hold. */
    private fun tap(x: Float) {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, x, down, eventTime = down)
        touch(MotionEvent.ACTION_UP, x, down, eventTime = down + 40)
        Thread.sleep(40)
    }

    private fun doubleTap(x: Float) {
        tap(x)
        Thread.sleep(80)
        tap(x)
    }

    /** Injects one touch event at [x] across the player (0 to 1), above the middle controls; returns its down time. */
    private fun touch(
        action: Int,
        x: Float,
        downTime: Long,
        eventTime: Long = SystemClock.uptimeMillis(),
        wait: Boolean = true,
    ): Long {
        val (screenX, screenY) = read {
            val at = IntArray(2)
            view.getLocationOnScreen(at)
            (at[0] + view.width * x) to (at[1] + view.height * 0.3f)
        }
        val event = MotionEvent.obtain(downTime, eventTime, action, screenX, screenY, 0)
        event.source = InputDevice.SOURCE_TOUCHSCREEN
        assertTrue("Injecting $event", automation.injectInputEvent(event, wait))
        event.recycle()
        if (wait) instrumentation.waitForIdleSync()
        return downTime
    }

    private fun main(block: () -> Unit) = instrumentation.runOnMainSync(block)

    private fun <T> read(block: () -> T): T {
        var value: T? = null
        instrumentation.runOnMainSync { value = block() }
        @Suppress("UNCHECKED_CAST")
        return value as T
    }

    private fun waitFor(timeoutMs: Long, condition: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + timeoutMs
        while (!read(condition)) {
            if (SystemClock.uptimeMillis() >= end) throw AssertionError("Timed out after $timeoutMs ms")
            Thread.sleep(50)
        }
    }

    private companion object {
        const val LEFT = 0.15f
        const val MIDDLE = 0.5f
        const val RIGHT = 0.85f
    }
}
