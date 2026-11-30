package org.flickplayer.android.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class PlaybackProgressTest {
    private val local = PlaybackProgress(30.0, 100.0, false, updated = 1_000, revision = 2)

    @Test
    fun theServersPositionWinsOnlyWhenNewerOnBothCounts() {
        assertSame(local, PlaybackProgress.choose(local, null))
        val remote = PlaybackProgress(60.0, 100.0, false, updated = 1_000, revision = 3)
        assertSame(remote, PlaybackProgress.choose(null, remote))
        assertSame(remote, PlaybackProgress.choose(local, remote))
        // Another device saved later by revision but with an older clock: keep ours.
        assertSame(local, PlaybackProgress.choose(local, remote.copy(updated = 999)))
        // Same revision: this device's latest checkpoint is not yet acknowledged.
        assertSame(local, PlaybackProgress.choose(local, remote.copy(revision = 2)))
        // Never synced here: any server revision is newer.
        val unsynced = local.copy(revision = null)
        assertSame(remote, PlaybackProgress.choose(unsynced, remote))
    }

    @Test
    fun resumeAndProgressBar() {
        assertEquals(30.0, local.resumePosition, 0.0)
        assertEquals(0.3f, local.fraction!!, 0.0001f)
        val finished = local.copy(finished = true)
        assertEquals(0.0, finished.resumePosition, 0.0)
        assertNull(finished.fraction)
        assertNull(local.copy(duration = 0.0).fraction)
        assertEquals(1f, local.copy(position = 120.0).fraction!!, 0f)
    }
}
