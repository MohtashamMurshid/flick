package org.flickplayer.android.playback

import android.content.Context
import android.net.Uri
import android.os.SystemClock
import android.util.Rational
import androidx.annotation.OptIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Tracks
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.flickplayer.android.R
import org.flickplayer.android.remote.PlaybackProgress
import org.flickplayer.android.remote.RemoteClient
import org.flickplayer.android.remote.RemoteError
import org.flickplayer.android.remote.RemoteQuality
import org.flickplayer.android.remote.RemoteVideo
import org.flickplayer.android.remote.SubtitleCues
import org.flickplayer.android.remote.SubtitleTrack
import org.flickplayer.android.ui.SeekSide
import org.flickplayer.android.ui.describe
import org.flickplayer.android.ui.describeConnection
import kotlin.math.abs
import kotlin.math.roundToInt

class PlaybackRequest(
    val title: String,
    val source: Source,
    /** Seconds. */
    val resume: Double,
    val save: (PlaybackProgress) -> Unit,
) {
    sealed interface Source {
        data class Local(val uri: Uri) : Source
        data class Remote(val client: RemoteClient, val video: RemoteVideo, val qualities: List<RemoteQuality>) : Source
    }

    val qualities: List<RemoteQuality>
        get() = (source as? Source.Remote)?.qualities.orEmpty()

    val isRemote: Boolean
        get() = source is Source.Remote
}

/**
 * One video in ExoPlayer. Remote media goes through OkHttp with the token
 * added to that server's requests only, so HLS segments and byte ranges need
 * no relay. Positions are saved every five seconds while playing, and at
 * once on pause, the end, a quality change, and close. Touch gestures seek
 * by [SEEK_STEP_MS] and hold for 2× through [seekStep] and [beginSpeedHold].
 */
@OptIn(UnstableApi::class)
class PlaybackSession(
    private val context: Context,
    val request: PlaybackRequest,
    muted: Boolean = false,
) {
    val player: ExoPlayer
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val remote = request.source as? PlaybackRequest.Source.Remote

    var quality by mutableStateOf(RemoteQuality.ORIGINAL)
        private set

    /** `audio_tracks[].track` for a transcode tier; null plays the first. */
    var audioTrack by mutableStateOf<Int?>(null)
        private set
    var loading by mutableStateOf(true)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var caption by mutableStateOf<String?>(null)
        private set
    var selectedSubtitle by mutableStateOf<SubtitleTrack?>(null)
        private set
    var subtitleError by mutableStateOf<String?>(null)
    var isPlaying by mutableStateOf(false)
        private set
    var videoAspect by mutableStateOf<Rational?>(null)
        private set

    /** Stalled for data after the video first showed, while it should be playing. */
    var buffering by mutableStateOf(false)
        private set

    /** True while a touch and hold plays at 2×. */
    var speedHeld by mutableStateOf(false)
        private set

    private var cues: SubtitleCues? = null
    private var subtitleJob: Job? = null
    private var preferredPosition = request.resume
    private var ready = false
    private var ended = false
    private var lastSavedPosition: Double? = null
    private var lastSavedFinished = false
    private var lastCheckpoint = 0L
    private val speedHold = SpeedHold()
    private val holdTarget = object : HoldTarget {
        override var speed: Float
            get() = player.playbackParameters.speed
            set(value) = player.setPlaybackSpeed(value)
        override var playWhenReady: Boolean
            get() = player.playWhenReady
            set(value) {
                player.playWhenReady = value
            }
    }

    private val listener = object : Player.Listener {
        override fun onPlaybackStateChanged(playbackState: Int) {
            when (playbackState) {
                Player.STATE_READY -> if (!ready) {
                    val duration = duration
                    if (duration != null && position > 0 && position >= duration - 0.5) player.seekTo(0)
                    ready = true
                    loading = false
                }
                Player.STATE_ENDED -> {
                    ended = true
                    checkpoint(force = true)
                }
                else -> Unit
            }
            updateBuffering()
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            updateBuffering()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            this@PlaybackSession.isPlaying = isPlaying
            if (!isPlaying) checkpoint(force = true)
        }

        override fun onPlayerError(error: PlaybackException) {
            loading = false
            this@PlaybackSession.error = describe(error)
        }

        override fun onVideoSizeChanged(videoSize: VideoSize) {
            if (videoSize.width > 0 && videoSize.height > 0) {
                videoAspect = Rational((videoSize.width * videoSize.pixelWidthHeightRatio).roundToInt(), videoSize.height)
            }
        }

        override fun onTracksChanged(tracks: Tracks) {
            // A track chosen in the player's own captions menu replaces a server subtitle.
            if (selectedSubtitle != null && tracks.groups.any { it.type == C.TRACK_TYPE_TEXT && it.isSelected }) {
                clearSubtitle()
            }
        }
    }

    init {
        val upstream = remote?.let { OkHttpDataSource.Factory(it.client.mediaCallFactory()) }
        val dataSources = if (upstream != null) DefaultDataSource.Factory(context, upstream) else DefaultDataSource.Factory(context)
        // A transcode segment that is not ready yet answers 504; give it time.
        val mediaSources = DefaultMediaSourceFactory(dataSources)
            .setLoadErrorHandlingPolicy(DefaultLoadErrorHandlingPolicy(6))
        // If a hardware decoder fails to start, try the next one, such as Android's software decoder.
        val renderers = DefaultRenderersFactory(context).setEnableDecoderFallback(true)
        player = ExoPlayer.Builder(context, renderers)
            .setMediaSourceFactory(mediaSources)
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(),
                true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setSeekBackIncrementMs(SEEK_STEP_MS)
            .setSeekForwardIncrementMs(SEEK_STEP_MS)
            .build()
        if (muted) player.volume = 0f
        player.addListener(listener)
        scope.launch {
            while (isActive) {
                tick()
                delay(250)
            }
        }
    }

    /** Server subtitles: sidecars, and at transcode tiers the file's text tracks too. */
    val subtitleTracks: List<SubtitleTrack>
        get() {
            val video = remote?.video ?: return emptyList()
            val sidecars = video.subtitles.map {
                SubtitleTrack(SubtitleTrack.Source.Sidecar(it.index), it.fileName, it.fileName.substringAfterLast('.', ""))
            }
            if (quality == RemoteQuality.ORIGINAL) return sidecars
            return sidecars + video.embeddedSubtitles.filter { it.text }.map {
                SubtitleTrack(
                    SubtitleTrack.Source.Embedded(it.track),
                    it.title ?: it.language ?: context.getString(R.string.track_number, it.track + 1),
                    "vtt",
                )
            }
        }

    /** Audio choices for a transcode tier; Original lists the file's tracks in the player's own menu. */
    val audioTracks: List<RemoteVideo.AudioTrack>
        get() = if (quality == RemoteQuality.ORIGINAL) emptyList() else remote?.video?.audioTracks.orEmpty().takeIf { it.size > 1 }.orEmpty()

    fun start() = open(preferredPosition, play = true)

    fun selectQuality(quality: RemoteQuality) {
        if (quality != this.quality) reopen { this.quality = quality }
    }

    fun selectAudio(track: Int) {
        if (track != (audioTrack ?: audioTracks.firstOrNull()?.track)) reopen { audioTrack = track }
    }

    fun retry() {
        val at = player.currentPosition.takeIf { it > 0 }?.let { it / 1000.0 } ?: preferredPosition
        open(at, play = true)
    }

    fun togglePlay() {
        if (player.isPlaying) player.pause() else player.play()
    }

    /** Whether a double-tap can seek: the video is open, without an error, and seekable. */
    val canSeek: Boolean
        get() = ready && error == null && player.isCurrentMediaItemSeekable

    /** Whether a touch and hold can play at 2×: the video is open, without an error, and not at its end. */
    val canHoldSpeed: Boolean
        get() = ready && error == null && !ended && player.playbackState != Player.STATE_ENDED

    /** Seeks [SEEK_STEP_MS] toward [side], kept between the start and the end. */
    fun seekStep(side: SeekSide) {
        if (!canSeek) return
        val delta = if (side == SeekSide.FORWARD) SEEK_STEP_MS else -SEEK_STEP_MS
        val duration = player.duration.takeIf { it != C.TIME_UNSET }
        player.seekTo(seekTarget(player.currentPosition, delta, duration))
    }

    /**
     * Plays at 2× until [endSpeedHold]. A paused video plays while held and
     * pauses again after. Nothing is saved: the menu's speed is put back.
     */
    fun beginSpeedHold(): Boolean {
        if (speedHold.active) return true
        if (!canHoldSpeed) return false
        speedHold.begin(holdTarget)
        speedHeld = true
        return true
    }

    fun endSpeedHold() {
        speedHold.end(holdTarget)
        speedHeld = false
    }

    fun selectSubtitle(track: SubtitleTrack?) {
        clearSubtitle()
        val remote = remote ?: return
        if (track == null) return
        selectedSubtitle = track
        player.trackSelectionParameters = player.trackSelectionParameters.buildUpon()
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
            .build()
        subtitleJob = scope.launch {
            try {
                val data = remote.client.subtitle(remote.video.id, track)
                val parsed = withContext(Dispatchers.Default) { SubtitleCues.parse(data, track.fileExtension) }
                cues = parsed
                caption = parsed.text(position)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                subtitleError = failure.describe(context)
                selectedSubtitle = null
            }
        }
    }

    /** Leaving the app stops playback; Picture in Picture keeps it going. */
    fun pauseForBackground() {
        endSpeedHold()
        player.pause()
        checkpoint(force = true)
    }

    fun close() {
        checkpoint(force = true)
        subtitleJob?.cancel()
        scope.cancel()
        player.removeListener(listener)
        player.release()
    }

    private fun reopen(change: () -> Unit) {
        val play = if (ready) !ended && player.playWhenReady else true
        if (ready) {
            preferredPosition = if (ended) 0.0 else position
            checkpoint(force = true)
        } else if (player.currentPosition > 0) {
            // After a failure, carry on from where it stopped.
            preferredPosition = position
        }
        change()
        open(preferredPosition, play)
    }

    private fun open(start: Double, play: Boolean) {
        ready = false
        ended = false
        loading = true
        buffering = false
        error = null
        selectedSubtitle?.let { if (it !in subtitleTracks) selectSubtitle(null) }
        val item = when (val source = request.source) {
            is PlaybackRequest.Source.Local -> MediaItem.fromUri(source.uri)
            is PlaybackRequest.Source.Remote -> MediaItem.Builder()
                .setUri(source.client.mediaUrl(source.video.id, quality, audio = audioTrack))
                .setMimeType(if (quality == RemoteQuality.ORIGINAL) null else MimeTypes.APPLICATION_M3U8)
                .build()
        }
        player.setMediaItem(item, (start * 1000).toLong())
        player.prepare()
        player.playWhenReady = play
    }

    private fun updateBuffering() {
        buffering = ready && player.playbackState == Player.STATE_BUFFERING && player.playWhenReady
    }

    private fun clearSubtitle() {
        subtitleJob?.cancel()
        selectedSubtitle = null
        cues = null
        caption = null
        subtitleError = null
    }

    private fun tick() {
        if (!ready) return
        val duration = duration
        if (ended && duration != null && position < duration - 1) ended = false
        caption = cues?.text(position)
        checkpoint()
    }

    private fun checkpoint(force: Boolean = false) {
        if (!ready) return
        val now = SystemClock.elapsedRealtime()
        val position = position
        if (!force && now - lastCheckpoint < 5_000) return
        if (ended == lastSavedFinished && abs(position - (lastSavedPosition ?: request.resume)) < 1) return
        request.save(PlaybackProgress(position, duration ?: 0.0, ended, System.currentTimeMillis() / 1000))
        lastCheckpoint = now
        lastSavedPosition = position
        lastSavedFinished = ended
    }

    private val position: Double
        get() = player.currentPosition.coerceAtLeast(0) / 1000.0

    private val duration: Double?
        get() {
            val value = player.duration
            if (value != C.TIME_UNSET && value > 0) return value / 1000.0
            return remote?.video?.duration?.takeIf { it > 0 }
        }

    private fun describe(error: PlaybackException): String {
        var cause: Throwable? = error
        while (cause != null) {
            if (cause is HttpDataSource.InvalidResponseCodeException) {
                return RemoteClient.responseError(cause.responseCode, cause.responseBody).describe(context)
            }
            cause = cause.cause
        }
        return when (error.errorCode) {
            PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
            PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT,
            -> if (remote != null) RemoteError.Unavailable().describeConnection(context) else unsupported()
            PlaybackException.ERROR_CODE_IO_FILE_NOT_FOUND,
            PlaybackException.ERROR_CODE_IO_NO_PERMISSION,
            -> if (remote == null) context.getString(R.string.error_local_file_gone) else unsupported()
            else -> unsupported()
        }
    }

    private fun unsupported(): String = context.getString(
        if (request.qualities.size > 1) R.string.error_playback_try_quality else R.string.error_playback_unsupported,
    )

    companion object {
        /** One double-tap, accessibility action, or Media3 rewind or fast-forward button. */
        const val SEEK_STEP_MS = 10_000L
    }
}
