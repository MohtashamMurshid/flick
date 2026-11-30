package org.flickplayer.android.ui

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat

/**
 * Android 17 lets an app reach devices on the local network, such as a Flick
 * server on the LAN, only after the person allows it, like iOS's Local
 * Network prompt.
 */
object LocalNetwork {
    const val PERMISSION = "android.permission.ACCESS_LOCAL_NETWORK"
    private const val FIRST_SDK = 37

    fun blocked(context: Context): Boolean =
        Build.VERSION.SDK_INT >= FIRST_SDK &&
            ContextCompat.checkSelfPermission(context, PERMISSION) != PackageManager.PERMISSION_GRANTED
}

/**
 * Runs an action after asking for local network access when Android requires
 * it. The action runs whatever the answer: a Tailscale address may not need it.
 */
@Composable
fun rememberLocalNetworkRequest(): (() -> Unit) -> Unit {
    val context = LocalContext.current
    var pending by remember { mutableStateOf<(() -> Unit)?>(null) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        pending?.invoke()
        pending = null
    }
    return { action ->
        if (LocalNetwork.blocked(context)) {
            pending = action
            launcher.launch(LocalNetwork.PERMISSION)
        } else {
            action()
        }
    }
}

/**
 * For an "Allow access" button after a failure: asks again, or opens Flick's
 * settings once Android no longer shows the prompt. Calls [onAllowed] if granted.
 */
@Composable
fun rememberLocalNetworkSettings(onAllowed: () -> Unit): () -> Unit {
    val context = LocalContext.current
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val activity = context.findActivity()
        when {
            granted -> onAllowed()
            activity != null && !activity.shouldShowRequestPermissionRationale(LocalNetwork.PERMISSION) ->
                context.startActivity(
                    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)),
                )
        }
    }
    return { launcher.launch(LocalNetwork.PERMISSION) }
}

internal tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is android.content.ContextWrapper -> baseContext.findActivity()
    else -> null
}
