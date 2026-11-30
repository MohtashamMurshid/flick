package org.flickplayer.android.ui

import android.graphics.Rect
import android.util.Rational
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import org.flickplayer.android.FlickViewModel
import org.flickplayer.android.R

private enum class Tab(@param:StringRes val label: Int, @param:DrawableRes val icon: Int, val tag: String) {
    LOCAL(R.string.tab_local, R.drawable.ic_movie, "tab-local"),
    REMOTE(R.string.tab_remote, R.drawable.ic_dns, "tab-remote"),
}

/**
 * The library tabs, or the player over the whole window. The tabs keep their
 * scroll positions while a video plays.
 */
@Composable
fun FlickApp(
    viewModel: FlickViewModel,
    inPictureInPicture: Boolean,
    onPictureInPicture: (Rational?, Boolean, Rect?) -> Unit,
) {
    val holder = rememberSaveableStateHolder()
    val session = viewModel.playback
    if (session != null) {
        PlayerScreen(session, inPictureInPicture, onClose = viewModel::closePlayback, onPictureInPicture = onPictureInPicture)
    } else {
        LaunchedEffect(Unit) { onPictureInPicture(null, false, null) }
        holder.SaveableStateProvider("library") { LibraryTabs(viewModel) }
    }
}

@Composable
private fun LibraryTabs(viewModel: FlickViewModel) {
    var tab by rememberSaveable { mutableStateOf(Tab.LOCAL) }
    val wide = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.width.toDp() } >= 600.dp
    val content: @Composable () -> Unit = {
        when (tab) {
            Tab.LOCAL -> LocalLibraryScreen(viewModel)
            Tab.REMOTE -> RemoteTab(viewModel)
        }
    }
    if (wide) {
        Row(Modifier.fillMaxSize()) {
            NavigationRail {
                Tab.entries.forEach { item ->
                    NavigationRailItem(
                        selected = tab == item,
                        onClick = { tab = item },
                        icon = { Icon(painterResource(item.icon), contentDescription = null) },
                        label = { Text(stringResource(item.label)) },
                        modifier = Modifier.testTag(item.tag),
                    )
                }
            }
            Box(Modifier.weight(1f).consumeWindowInsets(WindowInsets.safeDrawing.only(WindowInsetsSides.Start))) {
                content()
            }
        }
    } else {
        Scaffold(
            bottomBar = {
                NavigationBar {
                    Tab.entries.forEach { item ->
                        NavigationBarItem(
                            selected = tab == item,
                            onClick = { tab = item },
                            icon = { Icon(painterResource(item.icon), contentDescription = null) },
                            label = { Text(stringResource(item.label)) },
                            modifier = Modifier.testTag(item.tag),
                        )
                    }
                }
            },
        ) { padding ->
            Box(Modifier.padding(padding).consumeWindowInsets(padding)) { content() }
        }
    }
}
