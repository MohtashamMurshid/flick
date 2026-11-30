package org.flickplayer.android

import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.Rect
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import org.flickplayer.android.ui.FlickApp
import org.flickplayer.android.ui.theme.FlickTheme

class MainActivity : ComponentActivity() {
    private val viewModel: FlickViewModel by viewModels()
    private var inPictureInPicture by mutableStateOf(false)
    private var pictureAspect: Rational? = null
    private var pictureSource: Rect? = null
    private var playing = false
    private val supportsPictureInPicture by lazy {
        packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)
    }

    private val pictureInPictureReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            viewModel.playback?.togglePlay()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (BuildConfig.DEBUG && intent.getBooleanExtra(EXTRA_TEST_MUTED, false)) viewModel.muted = true
        if (savedInstanceState == null) handle(intent)
        ContextCompat.registerReceiver(
            this,
            pictureInPictureReceiver,
            IntentFilter(ACTION_TOGGLE_PLAYBACK),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        addOnPictureInPictureModeChangedListener { inPictureInPicture = it.isInPictureInPictureMode }
        setContent {
            FlickTheme {
                FlickApp(viewModel, inPictureInPicture, ::updatePictureInPicture)
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        // Android 12 and later enter on their own through setAutoEnterEnabled.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S && supportsPictureInPicture && playing) {
            enterPictureInPictureMode(pictureInPictureParams())
        }
    }

    override fun onStop() {
        super.onStop()
        // No background audio: closing Picture in Picture or leaving the app pauses.
        if (!isChangingConfigurations) viewModel.playback?.pauseForBackground()
    }

    override fun onDestroy() {
        unregisterReceiver(pictureInPictureReceiver)
        super.onDestroy()
    }

    /** Called by the player screen as the video's shape, place, and playing state change; null when closed. */
    private fun updatePictureInPicture(aspect: Rational?, playing: Boolean, source: Rect?) {
        pictureAspect = aspect
        pictureSource = source
        this.playing = playing
        if (supportsPictureInPicture) setPictureInPictureParams(pictureInPictureParams())
    }

    private fun pictureInPictureParams(): PictureInPictureParams {
        val builder = PictureInPictureParams.Builder()
        pictureAspect?.let { builder.setAspectRatio(clamp(it)) }
        // Where the video is on screen, so the window shrinks from the picture itself.
        builder.setSourceRectHint(pictureSource)
        val toggle = RemoteAction(
            Icon.createWithResource(this, if (playing) R.drawable.ic_pip_pause else R.drawable.ic_pip_play),
            getString(if (playing) R.string.pip_pause else R.string.pip_play),
            getString(if (playing) R.string.pip_pause else R.string.pip_play),
            PendingIntent.getBroadcast(
                this,
                0,
                Intent(ACTION_TOGGLE_PLAYBACK).setPackage(packageName),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            ),
        )
        builder.setActions(if (viewModel.playback != null) listOf(toggle) else emptyList())
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(viewModel.playback != null && playing)
            builder.setSeamlessResizeEnabled(false)
        }
        return builder.build()
    }

    private fun handle(intent: Intent?) {
        val uri = when (intent?.action) {
            Intent.ACTION_VIEW -> intent.data
            Intent.ACTION_SEND -> IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
            else -> null
        } ?: return
        viewModel.openExternal(uri)
    }

    private companion object {
        const val ACTION_TOGGLE_PLAYBACK = "org.flickplayer.android.TOGGLE_PLAYBACK"
        const val EXTRA_TEST_MUTED = "org.flickplayer.android.TEST_MUTED"
        val WIDEST = Rational(239, 100)
        val TALLEST = Rational(100, 239)

        /** Picture in Picture accepts shapes between 1:2.39 and 2.39:1. */
        fun clamp(aspect: Rational): Rational = when {
            aspect > WIDEST -> WIDEST
            aspect < TALLEST -> TALLEST
            else -> aspect
        }
    }
}
