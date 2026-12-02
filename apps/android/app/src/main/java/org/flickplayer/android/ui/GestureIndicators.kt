package org.flickplayer.android.ui

import android.animation.ValueAnimator
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.flickplayer.android.R
import org.flickplayer.android.playback.PlaybackSession
import kotlin.math.abs

/** One seek in a double-tap run: [steps] so far, and where the tap was in the player, if it was a tap. */
data class SeekFeedback(val side: SeekSide, val steps: Int, val x: Float?, val y: Float?, val at: Long)

/** False when the system's "Remove animations" is on: indicators then appear, change, and go without motion. */
private fun animationsEnabled(): Boolean = ValueAnimator.areAnimatorsEnabled()

private val ArcFill = Color.Black.copy(alpha = 0.35f)
private val TextShadow = Shadow(Color.Black.copy(alpha = 0.6f), blurRadius = 6f)

/**
 * YouTube's double-tap feedback: an arc over the side being sought, with
 * arrows and the run's total ("20 seconds"), and a ripple from each tap.
 * It draws only, so touches pass through to the player under it.
 */
@Composable
fun SeekIndicator(feedback: SeekFeedback?, modifier: Modifier = Modifier) {
    val animate = animationsEnabled()
    // The last run stays on screen while it fades out.
    val last = remember { arrayOfNulls<SeekFeedback>(1) }
    if (feedback != null) last[0] = feedback
    AnimatedVisibility(
        visible = feedback != null,
        enter = if (animate) fadeIn(tween(100)) else EnterTransition.None,
        exit = if (animate) fadeOut(tween(250)) else ExitTransition.None,
        modifier = modifier,
    ) {
        val shown = feedback ?: last[0] ?: return@AnimatedVisibility
        SeekArc(shown, animate)
    }
}

@Composable
private fun SeekArc(feedback: SeekFeedback, animate: Boolean) {
    val forward = feedback.side == SeekSide.FORWARD
    val seconds = (feedback.steps * PlaybackSession.SEEK_STEP_MS / 1000).toInt()
    val label = pluralStringResource(R.plurals.seek_seconds, seconds, seconds)
    val description = pluralStringResource(
        if (forward) R.plurals.seek_forward_seconds else R.plurals.seek_back_seconds,
        seconds,
        seconds,
    )
    val ripple = remember { Animatable(1f) }
    LaunchedEffect(feedback) {
        if (animate && feedback.x != null) {
            ripple.snapTo(0f)
            ripple.animateTo(1f, tween(500, easing = LinearOutSlowInEasing))
        } else {
            ripple.snapTo(1f)
        }
    }
    Box(Modifier.fillMaxSize()) {
        Canvas(Modifier.fillMaxSize()) {
            clipPath(seekArc(size, forward)) {
                drawRect(ArcFill)
                val x = feedback.x
                val y = feedback.y
                val progress = ripple.value
                if (x != null && y != null && progress < 1f) {
                    drawCircle(
                        Color.White.copy(alpha = 0.3f * (1 - progress)),
                        radius = size.width * TapZone.SIDE_FRACTION * (0.15f + 0.85f * progress),
                        center = Offset(x, y),
                    )
                }
            }
        }
        Column(
            Modifier
                .align(if (forward) Alignment.CenterEnd else Alignment.CenterStart)
                .fillMaxWidth(TapZone.SIDE_FRACTION)
                .clearAndSetSemantics {
                    contentDescription = description
                    liveRegion = LiveRegionMode.Polite
                    testTag = "seek-indicator"
                },
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            SeekArrows(forward, animate, arrow = 14.dp)
            Text(
                label,
                color = Color.White,
                style = MaterialTheme.typography.labelLarge.copy(shadow = TextShadow),
                fontWeight = FontWeight.SemiBold,
            )
        }
    }
}

/**
 * The arc's region: an ellipse centered on the player's edge, as wide as a
 * tap side at the middle and taller than the player, so its curve is gentle.
 */
private fun seekArc(size: Size, forward: Boolean): Path {
    val reach = size.width * TapZone.SIDE_FRACTION
    val edge = if (forward) size.width else 0f
    return Path().apply {
        addOval(Rect(edge - reach, -size.height * 0.25f, edge + reach, size.height * 1.25f))
    }
}

/** Three arrows that light one after another in the direction of the seek; still without animations. */
@Composable
private fun SeekArrows(forward: Boolean, animate: Boolean, arrow: Dp) {
    val phase = if (animate) {
        val transition = rememberInfiniteTransition(label = "arrows")
        val value by transition.animateFloat(
            initialValue = 0f,
            targetValue = 3f,
            animationSpec = infiniteRepeatable(tween(900, easing = LinearEasing), RepeatMode.Restart),
            label = "arrow phase",
        )
        value
    } else {
        null
    }
    Canvas(Modifier.size(width = arrow * 3, height = arrow)) {
        val width = size.width / 3
        scale(scaleX = if (forward) 1f else -1f, scaleY = 1f) {
            for (index in 0 until 3) {
                // Lit arrow at full strength, its neighbours fading.
                val alpha = if (phase == null) 1f else 0.3f + 0.7f * (1f - abs(phase - index - 0.5f)).coerceIn(0f, 1f)
                val left = index * width
                val path = Path().apply {
                    moveTo(left + width * 0.15f, 0f)
                    lineTo(left + width * 0.85f, size.height / 2)
                    lineTo(left + width * 0.15f, size.height)
                    close()
                }
                drawPath(path, Color.White.copy(alpha = alpha))
            }
        }
    }
}

/** "2×" at the top center while a touch and hold plays faster. */
@Composable
fun SpeedHoldPill(visible: Boolean, modifier: Modifier = Modifier) {
    val animate = animationsEnabled()
    val description = stringResource(R.string.speed_hold_description)
    AnimatedVisibility(
        visible = visible,
        enter = if (animate) fadeIn(tween(120)) else EnterTransition.None,
        exit = if (animate) fadeOut(tween(120)) else ExitTransition.None,
        modifier = modifier,
    ) {
        Row(
            Modifier
                .background(Color.Black.copy(alpha = 0.6f), RoundedCornerShape(percent = 50))
                .padding(horizontal = 14.dp, vertical = 6.dp)
                .clearAndSetSemantics {
                    contentDescription = description
                    testTag = "speed-hold"
                },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.speed_hold),
                color = Color.White,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
            )
            SeekArrows(forward = true, animate, arrow = 9.dp)
        }
    }
}
