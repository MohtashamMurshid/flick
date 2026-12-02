package org.flickplayer.android.ui

import android.graphics.Rect
import android.os.SystemClock
import android.util.Rational
import android.view.View
import android.view.ViewGroup
import androidx.activity.compose.BackHandler
import androidx.annotation.OptIn
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.media3.common.text.Cue
import androidx.media3.common.util.UnstableApi
import androidx.media3.ui.PlayerView
import androidx.media3.ui.SubtitleView
import org.flickplayer.android.R
import org.flickplayer.android.playback.PlaybackSession
import org.flickplayer.android.remote.RemoteQuality

/**
 * Media3's PlayerView with its own controls (seek, captions for tracks inside
 * the file, audio tracks, speed) under a bar for server subtitles, transcode
 * audio, and quality. Server subtitles are drawn in the system caption style.
 * Outside Picture in Picture, double-tapping a side seeks and touch and hold
 * plays at 2× ([FlickPlayerView]). "Opening video…" and the buffering spinner
 * wait 300 ms before showing and then stay at least 400 ms.
 */
@OptIn(UnstableApi::class)
@Composable
fun PlayerScreen(
    session: PlaybackSession,
    inPictureInPicture: Boolean,
    onClose: () -> Unit,
    onPictureInPicture: (Rational?, Boolean, Rect?) -> Unit,
) {
    var controlsVisible by remember { mutableStateOf(true) }
    // An open menu keeps the bar, and its menu, on screen past the controls' timeout.
    var menuOpen by remember { mutableStateOf(false) }
    var playerView by remember { mutableStateOf<FlickPlayerView?>(null) }
    var videoRect by remember { mutableStateOf<Rect?>(null) }
    var seekFeedback by remember(session) { mutableStateOf<SeekFeedback?>(null) }
    val actions = remember(session) {
        object : FlickPlayerView.Actions {
            override fun canSeek() = session.canSeek

            override fun canHold() = session.canHoldSpeed

            override fun seek(side: SeekSide, steps: Int, x: Float?, y: Float?) {
                if (!session.canSeek) return
                session.seekStep(side)
                seekFeedback = SeekFeedback(side, steps, x, y, SystemClock.uptimeMillis())
            }

            override fun seekEnded() {
                seekFeedback = null
            }

            override fun holdStarted(): Boolean {
                if (!session.beginSpeedHold()) return false
                // The controls step aside for the 2× pill, as on YouTube.
                playerView?.hideController()
                return true
            }

            override fun holdEnded() = session.endSpeedHold()
        }
    }
    val opening = rememberDelayedVisibility(session.loading && session.error == null, key = session)
    val buffering = rememberDelayedVisibility(session.buffering && session.error == null, key = session)
    BackHandler(onBack = onClose)
    ImmersiveMode()
    LaunchedEffect(session, session.videoAspect, session.isPlaying, videoRect) {
        onPictureInPicture(session.videoAspect, session.isPlaying, videoRect)
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView(
            factory = { context ->
                FlickPlayerView(context).apply {
                    player = session.player
                    setShowSubtitleButton(true)
                    setShowNextButton(false)
                    setShowPreviousButton(false)
                    setControllerVisibilityListener(
                        PlayerView.ControllerVisibilityListener { controlsVisible = it == View.VISIBLE },
                    )
                    // Server subtitles share the video's frame with the player's own captions.
                    val captions = SubtitleView(context).apply {
                        setUserDefaultStyle()
                        setUserDefaultTextSize()
                    }
                    val frame = subtitleView?.parent as? ViewGroup
                    frame?.addView(
                        captions,
                        ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT),
                    )
                    // The frame takes the video's shape: Picture in Picture starts from it.
                    frame?.addOnLayoutChangeListener { view, _, _, _, _, _, _, _, _ ->
                        val rect = Rect()
                        videoRect = if (view.getGlobalVisibleRect(rect)) rect else null
                    }
                    tag = captions
                    playerView = this
                }
            },
            update = { view ->
                if (view.player !== session.player) view.player = session.player
                view.useController = !inPictureInPicture && session.error == null
                view.actions = actions
                view.gesturesEnabled = !inPictureInPicture && session.error == null
                view.bufferingIndicator.visibility = if (buffering) View.VISIBLE else View.GONE
                view.keepScreenOn = session.isPlaying
                (view.tag as? SubtitleView)?.setCues(
                    session.caption?.let { listOf(Cue.Builder().setText(it).build()) } ?: emptyList(),
                )
            },
            onRelease = {
                // Ends a hold and puts the speed back before the view lets go of the session.
                it.gesturesEnabled = false
                it.actions = null
                it.player = null
                playerView = null
            },
            modifier = Modifier.fillMaxSize().testTag("player"),
        )

        if (!inPictureInPicture) {
            SeekIndicator(seekFeedback, Modifier.fillMaxSize())
            SpeedHoldPill(
                session.speedHeld,
                Modifier
                    .align(Alignment.TopCenter)
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                    .padding(top = 16.dp),
            )
            AnimatedVisibility(
                // A hold hides the bar with the controls, even if they were already hidden, for the 2× pill.
                visible = (controlsVisible || menuOpen || session.error != null) && !session.speedHeld,
                enter = fadeIn(),
                exit = fadeOut(),
                modifier = Modifier.align(Alignment.TopCenter),
            ) {
                PlayerTopBar(session, onClose) { open ->
                    menuOpen = open
                    // Restart the controls' timeout once a menu closes.
                    if (!open) playerView?.showController()
                }
            }
            val error = session.error
            if (error != null) {
                PlaybackError(error, onRetry = session::retry, onClose = onClose)
            } else if (opening) {
                Row(
                    Modifier
                        .align(Alignment.Center)
                        .background(Color.Black.copy(alpha = 0.8f), RoundedCornerShape(12.dp))
                        .padding(horizontal = 20.dp, vertical = 14.dp)
                        .testTag("opening-video"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    CircularProgressIndicator(Modifier.size(22.dp), color = Color.White, strokeWidth = 2.dp)
                    Text(stringResource(R.string.opening_video), color = Color.White)
                }
            }
        }
    }

    session.subtitleError?.let { message ->
        AlertDialog(
            onDismissRequest = { session.subtitleError = null },
            title = { Text(stringResource(R.string.subtitles_unavailable)) },
            text = { Text(message) },
            confirmButton = { TextButton(onClick = { session.subtitleError = null }) { Text(stringResource(R.string.ok)) } },
        )
    }
}

@Composable
private fun PlayerTopBar(session: PlaybackSession, onClose: () -> Unit, onMenu: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(Brush.verticalGradient(listOf(Color.Black.copy(alpha = 0.75f), Color.Transparent)))
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
            .padding(horizontal = 4.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = onClose, modifier = Modifier.testTag("close-player")) {
            Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.close_player), tint = Color.White)
        }
        Text(
            session.request.title,
            color = Color.White,
            style = MaterialTheme.typography.titleMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f).testTag("playing-title"),
        )
        val subtitles = session.subtitleTracks
        if (subtitles.isNotEmpty()) {
            ChoiceMenu(
                icon = R.drawable.ic_subtitles,
                label = stringResource(R.string.server_subtitles),
                value = session.selectedSubtitle?.name ?: stringResource(R.string.subtitles_off),
                tag = "server-subtitles",
                options = listOf(stringResource(R.string.subtitles_off) to (session.selectedSubtitle == null)) +
                    subtitles.map { it.name to (it == session.selectedSubtitle) },
                onSelect = { index -> session.selectSubtitle(if (index == 0) null else subtitles[index - 1]) },
                onMenu = onMenu,
            )
        }
        val audio = session.audioTracks
        if (audio.isNotEmpty()) {
            val current = session.audioTrack ?: audio.first().track
            val names = audio.map { it.title ?: it.language ?: stringResource(R.string.track_number, it.track + 1) }
            ChoiceMenu(
                icon = R.drawable.ic_audiotrack,
                label = stringResource(R.string.audio_track),
                value = names[audio.indexOfFirst { it.track == current }.coerceAtLeast(0)],
                tag = "audio-track",
                options = audio.mapIndexed { index, track -> names[index] to (track.track == current) },
                onSelect = { index -> session.selectAudio(audio[index].track) },
                onMenu = onMenu,
            )
        }
        if (session.request.isRemote) QualityMenu(session, onMenu)
    }
}

@Composable
private fun ChoiceMenu(
    icon: Int,
    label: String,
    value: String,
    tag: String,
    options: List<Pair<String, Boolean>>,
    onSelect: (Int) -> Unit,
    onMenu: (Boolean) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    fun show(value: Boolean) {
        open = value
        onMenu(value)
    }
    Box {
        IconButton(
            onClick = { show(true) },
            modifier = Modifier.testTag(tag).semantics { stateDescription = value },
        ) {
            Icon(painterResource(icon), contentDescription = label, tint = Color.White)
        }
        DropdownMenu(expanded = open, onDismissRequest = { show(false) }) {
            options.forEachIndexed { index, (name, selected) ->
                DropdownMenuItem(
                    text = { Text(name) },
                    leadingIcon = { CheckMark(selected) },
                    onClick = {
                        show(false)
                        onSelect(index)
                    },
                )
            }
        }
    }
}

@Composable
private fun QualityMenu(session: PlaybackSession, onMenu: (Boolean) -> Unit) {
    var open by remember { mutableStateOf(false) }
    fun show(value: Boolean) {
        open = value
        onMenu(value)
    }
    val qualities = session.request.qualities
    val current = qualityLabel(session.quality)
    val description = stringResource(R.string.quality)
    Box {
        TextButton(
            onClick = { show(true) },
            modifier = Modifier.testTag("quality").semantics {
                contentDescription = description
                stateDescription = current
            },
        ) {
            Text(current, color = Color.White)
        }
        DropdownMenu(expanded = open, onDismissRequest = { show(false) }) {
            qualities.forEach { quality ->
                DropdownMenuItem(
                    text = { Text(qualityLabel(quality)) },
                    leadingIcon = { CheckMark(quality == session.quality) },
                    onClick = {
                        show(false)
                        session.selectQuality(quality)
                    },
                )
            }
            if (qualities.size == 1) {
                DropdownMenuItem(text = { Text(stringResource(R.string.original_only)) }, onClick = {}, enabled = false)
            }
        }
    }
}

@Composable
private fun CheckMark(selected: Boolean) {
    if (selected) {
        Icon(painterResource(R.drawable.ic_check), contentDescription = null)
    } else {
        Box(Modifier.size(24.dp))
    }
}

@Composable
private fun qualityLabel(quality: RemoteQuality): String = stringResource(
    when (quality) {
        RemoteQuality.ORIGINAL -> R.string.quality_original
        RemoteQuality.HIGH_1080 -> R.string.quality_1080p_high
        RemoteQuality.STANDARD_1080 -> R.string.quality_1080p
        RemoteQuality.LOW_720 -> R.string.quality_720p
        RemoteQuality.DATA_480 -> R.string.quality_480p
    },
)

@Composable
private fun PlaybackError(message: String, onRetry: () -> Unit, onClose: () -> Unit) {
    Box(Modifier.fillMaxSize().background(Color.Black).testTag("playback-error"), contentAlignment = Alignment.Center) {
        Column(
            Modifier.widthIn(max = 440.dp).padding(32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(painterResource(R.drawable.ic_error), contentDescription = null, tint = Color.White, modifier = Modifier.size(48.dp))
            Text(stringResource(R.string.playback_failed), color = Color.White, style = MaterialTheme.typography.titleLarge)
            Text(message, color = Color.White.copy(alpha = 0.8f), textAlign = TextAlign.Center)
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Button(onClick = onRetry) { Text(stringResource(R.string.retry)) }
                OutlinedButton(onClick = onClose) { Text(stringResource(R.string.close_player), color = Color.White) }
            }
        }
    }
}

/** Hides the status and navigation bars while the player is open; a swipe shows them for a moment. */
@Composable
private fun ImmersiveMode() {
    val view = LocalView.current
    DisposableEffect(view) {
        val window = view.context.findActivity()?.window ?: return@DisposableEffect onDispose {}
        val controller = WindowCompat.getInsetsController(window, view)
        controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { controller.show(WindowInsetsCompat.Type.systemBars()) }
    }
}
