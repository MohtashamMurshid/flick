package org.flickplayer.android

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteractionsProvider
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Drives the real app against a loopback flick-serve, as apps/android/README.md
 * describes. Pass `-e flickAddress 10.0.2.2:PORT -e flickCode 123456` for the
 * remote test; the local test needs one video already added. Playback is muted.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class PlaybackTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    private lateinit var scenario: ActivityScenario<MainActivity>
    private val arguments = InstrumentationRegistry.getArguments()
    private val context: Context = ApplicationProvider.getApplicationContext()

    @Before
    fun launch() {
        val intent = Intent(context, MainActivity::class.java)
            .putExtra("org.flickplayer.android.TEST_MUTED", true)
        scenario = ActivityScenario.launch(intent)
    }

    @After
    fun close() {
        scenario.close()
    }

    @Test
    fun pairBrowseAndPlayRemoteVideo() {
        val address = arguments.getString("flickAddress")
        val code = arguments.getString("flickCode")
        assumeTrue("Pass flickAddress and flickCode", address != null && code != null)

        compose.onNodeWithTag("tab-remote").performClick()
        compose.onNodeWithTag("add-server").performClick()
        compose.onNodeWithTag("server-address").performTextInput(address!!)
        compose.onNodeWithTag("pairing-code").performTextInput(code!!)
        compose.onNodeWithTag("pair-server").performClick()

        val episode = hasTestTag("remote-video") and hasText("S01E02", substring = true)
        compose.waitUntilAtLeastOneExists(episode, 20_000)
        compose.onNodeWithText("Flick Test").assertExists()
        compose.onNodeWithText("Season 1, Episode 2").assertExists()
        screenshot("remote-library")

        compose.onNode(episode).performClick()
        waitForPlayback()
        Thread.sleep(3_000)
        screenshot("remote-original")
        assertTrue("Original should be playing", player { it.isPlaying })

        // The episode resumes where the last run left it; the cue runs from 0.5 to 20 s.
        player { it.seekTo(2_000) }
        showControls()
        compose.onNodeWithTag("server-subtitles").performClick()
        compose.onNodeWithText("Flick Test S01E02.en.srt").performClick()
        compose.waitUntil(10_000) { session { it.caption } == "Flick sidecar subtitle" }
        screenshot("remote-subtitles")

        showControls()
        compose.onNodeWithTag("quality").performClick()
        compose.onNodeWithText("480p").performClick()
        waitForPlayback()
        Thread.sleep(4_000)
        screenshot("remote-480p")
        assertTrue("480p should be playing", player { it.isPlaying })
        val position = player { it.currentPosition }
        assertTrue("480p should resume past the switch point, at $position ms", position > 4_000)
        // The cue ends at 20 s, so check the choice survived the switch rather than the text.
        assertEquals("Flick Test S01E02.en.srt", session { it.selectedSubtitle?.name })

        showControls()
        compose.onNodeWithTag("close-player").performClick()
        compose.waitUntilAtLeastOneExists(episode, 5_000)
        screenshot("remote-library-after")
    }

    @Test
    fun audioChoiceAtATranscodeTier() {
        assumeTrue("Pair first with pairBrowseAndPlayRemoteVideo", arguments.getString("flickAddress") != null)
        compose.onNodeWithTag("tab-remote").performClick()
        compose.waitUntilAtLeastOneExists(hasTestTag("server"), 5_000)
        compose.onNodeWithTag("server").performClick()
        val film = hasTestTag("remote-video") and hasText("Generated Film", substring = true)
        compose.waitUntilAtLeastOneExists(film, 20_000)
        compose.onNode(film).performClick()
        waitForPlayback()
        showControls()
        compose.onNodeWithTag("quality").performClick()
        compose.onNodeWithText("720p").performClick()
        waitForPlayback()
        showControls()
        compose.onNodeWithTag("audio-track").performClick()
        compose.onNodeWithText("Commentary").performClick()
        waitForPlayback()
        Thread.sleep(2_000)
        screenshot("remote-720p-commentary")
        val uri = player { it.currentMediaItem?.localConfiguration?.uri.toString() }
        assertTrue(uri, uri.endsWith("/720p/index.m3u8?audio=1"))
        assertTrue(player { it.isPlaying })
        showControls()
        compose.onNodeWithTag("close-player").performClick()
    }

    @Test
    fun localPlaybackResumes() {
        val video = hasTestTag("local-video")
        compose.waitUntilAtLeastOneExists(video, 10_000)
        screenshot("local-library")
        compose.onNode(video).performClick()
        waitForPlayback()
        Thread.sleep(4_000)
        screenshot("local-playback")
        showControls()
        compose.onNodeWithTag("close-player").performClick()
        compose.waitUntilAtLeastOneExists(video, 5_000)
        val saved = (context as FlickApplication).store.let { store -> store.progress(store.localVideos.first()) }
        assertNotNull(saved)
        assertTrue("Saved ${saved!!.position}", saved.position > 2)
        screenshot("local-library-progress")

        compose.onNode(video).performClick()
        waitForPlayback()
        val resumed = player { it.currentPosition } / 1000.0
        assertTrue("Resumed at $resumed, saved ${saved.position}", resumed >= saved.position - 1)
        Thread.sleep(1_000)
        showControls()
        screenshot("local-resume")
        compose.onNodeWithTag("close-player").performClick()
    }

    private fun waitForPlayback() {
        compose.waitUntilAtLeastOneExists(hasTestTag("playing-title"), 10_000)
        compose.waitUntil(30_000) { session { !it.loading } }
        compose.onNodeWithTag("playback-error").assertDoesNotExist()
    }

    /** Media3 hides its controls, and the bar above them, after a few seconds. */
    private fun showControls() {
        if (compose.onAllNodesWithTagCount("close-player") == 0) {
            compose.onNodeWithTag("player").performClick()
            compose.waitUntilAtLeastOneExists(hasTestTag("close-player"), 3_000)
        }
    }

    private fun SemanticsNodeInteractionsProvider.onAllNodesWithTagCount(tag: String) =
        onAllNodes(hasTestTag(tag)).fetchSemanticsNodes().size

    private fun <T> session(read: (org.flickplayer.android.playback.PlaybackSession) -> T): T {
        var value: T? = null
        scenario.onActivity { activity ->
            value = read(checkNotNull(ViewModelProvider(activity)[FlickViewModel::class.java].playback))
        }
        @Suppress("UNCHECKED_CAST")
        return value as T
    }

    private fun <T> player(read: (androidx.media3.exoplayer.ExoPlayer) -> T): T = session { read(it.player) }

    private fun screenshot(name: String) {
        val bitmap = InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot() ?: return
        val folder = File(context.getExternalFilesDir(null), "screenshots").apply { mkdirs() }
        File(folder, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
