package org.flickplayer.android.ui

import android.content.ActivityNotFoundException
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlinx.coroutines.launch
import org.flickplayer.android.FlickViewModel
import org.flickplayer.android.R
import org.flickplayer.android.library.LocalVideo
import org.flickplayer.android.library.Thumbnails

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LocalLibraryScreen(viewModel: FlickViewModel) {
    val store = viewModel.store
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    var refreshing by remember { mutableStateOf(false) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isNotEmpty()) viewModel.addLocal(uris)
    }
    val choose: () -> Unit = {
        try {
            picker.launch(arrayOf("video/*"))
        } catch (_: ActivityNotFoundException) {
            viewModel.notice = context.getString(R.string.no_file_picker)
        }
    }

    LifecycleResumeEffect(Unit) {
        val job = scope.launch { store.refreshLocal() }
        onPauseOrDispose { job.cancel() }
    }
    LaunchedEffect(viewModel.notice) {
        viewModel.notice?.let {
            snackbar.showSnackbar(it)
            viewModel.notice = null
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.tab_local)) },
                actions = {
                    IconButton(onClick = choose, modifier = Modifier.testTag("add-videos")) {
                        Icon(painterResource(R.drawable.ic_add), contentDescription = stringResource(R.string.add_videos))
                    }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { padding ->
        val videos = store.localVideos
        if (videos.isEmpty()) {
            MessageState(
                title = stringResource(R.string.no_videos),
                message = stringResource(R.string.no_local_videos_description),
                icon = R.drawable.ic_movie,
                modifier = Modifier.padding(padding),
            ) {
                Button(onClick = choose) { Text(stringResource(R.string.add_videos)) }
            }
        } else {
            PullToRefreshBox(
                isRefreshing = refreshing,
                onRefresh = {
                    scope.launch {
                        refreshing = true
                        store.refreshLocal()
                        refreshing = false
                    }
                },
                modifier = Modifier.padding(padding).fillMaxSize(),
            ) {
                LazyColumn(Modifier.fillMaxSize()) {
                    items(videos, key = { it.uri }) { video ->
                        LocalRow(viewModel, video)
                    }
                }
            }
        }
    }
}

@Composable
private fun LocalRow(viewModel: FlickViewModel, video: LocalVideo) {
    val store = viewModel.store
    val context = LocalContext.current
    val missing = video.uri in store.unavailable
    var menu by remember { mutableStateOf(false) }
    VideoRow(
        title = video.title,
        detail = if (missing) stringResource(R.string.local_file_unavailable) else null,
        progress = store.progress(video)?.fraction,
        thumbnailKey = Thumbnails.localKey(video.uri),
        loadThumbnail = { Thumbnails.local(context, video.uri) },
        onClick = { viewModel.playLocal(video) },
        modifier = Modifier.testTag("local-video"),
        trailing = {
            Box {
                IconButton(onClick = { menu = true }) {
                    Icon(
                        painterResource(R.drawable.ic_more_vert),
                        contentDescription = stringResource(R.string.more_options, video.title),
                    )
                }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.remove_from_list)) },
                        onClick = {
                            menu = false
                            store.removeLocal(video)
                        },
                    )
                }
            }
        },
    )
}
