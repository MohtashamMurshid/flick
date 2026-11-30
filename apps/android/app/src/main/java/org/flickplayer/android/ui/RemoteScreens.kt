package org.flickplayer.android.ui

import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.flickplayer.android.FlickViewModel
import org.flickplayer.android.R
import org.flickplayer.android.library.PairedServer
import org.flickplayer.android.library.Thumbnails
import org.flickplayer.android.remote.RemoteClient
import org.flickplayer.android.remote.RemoteLibrary
import org.flickplayer.android.remote.RemoteVideo

/** Paired servers, and the library of the one that is open. */
@Composable
fun RemoteTab(viewModel: FlickViewModel) {
    var openId by rememberSaveable { mutableStateOf<String?>(null) }
    // Null: no dialog. Empty: add a server. Otherwise: pair that server again.
    var pairing by rememberSaveable { mutableStateOf<String?>(null) }
    val open = viewModel.store.servers.firstOrNull { it.id == openId }

    if (open != null) {
        BackHandler { openId = null }
        RemoteLibraryScreen(viewModel, open, onBack = { openId = null }, onPairAgain = { pairing = open.id })
    } else {
        RemoteServersScreen(
            viewModel,
            onOpen = { openId = it.id },
            onAdd = { pairing = "" },
            onPairAgain = { pairing = it.id },
        )
    }

    pairing?.let { id ->
        val server = viewModel.store.servers.firstOrNull { it.id == id }
        PairServerDialog(
            viewModel,
            server,
            onDismiss = { pairing = null },
            onPaired = {
                pairing = null
                openId = it.id
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RemoteServersScreen(
    viewModel: FlickViewModel,
    onOpen: (PairedServer) -> Unit,
    onAdd: () -> Unit,
    onPairAgain: (PairedServer) -> Unit,
) {
    var forgetting by remember { mutableStateOf<PairedServer?>(null) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.tab_remote)) },
                actions = {
                    IconButton(onClick = onAdd, modifier = Modifier.testTag("add-server")) {
                        Icon(painterResource(R.drawable.ic_add), contentDescription = stringResource(R.string.add_server))
                    }
                },
            )
        },
    ) { padding ->
        val servers = viewModel.store.servers
        if (servers.isEmpty()) {
            MessageState(
                title = stringResource(R.string.no_remote_libraries),
                message = stringResource(R.string.no_remote_libraries_description),
                icon = R.drawable.ic_dns,
                modifier = Modifier.padding(padding),
            ) {
                Button(onClick = onAdd) { Text(stringResource(R.string.add_server)) }
            }
        } else {
            LazyColumn(Modifier.padding(padding).fillMaxSize()) {
                items(servers, key = { it.id }) { server ->
                    var menu by remember { mutableStateOf(false) }
                    ListItem(
                        modifier = Modifier.clickable(role = Role.Button) { onOpen(server) }.testTag("server"),
                        supportingContent = { Text(server.address.label) },
                        trailingContent = {
                            Box {
                                IconButton(onClick = { menu = true }) {
                                    Icon(
                                        painterResource(R.drawable.ic_more_vert),
                                        contentDescription = stringResource(R.string.more_options, server.name),
                                    )
                                }
                                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                    DropdownMenuItem(
                                        text = { Text(stringResource(R.string.pair_again)) },
                                        onClick = {
                                            menu = false
                                            onPairAgain(server)
                                        },
                                    )
                                    DropdownMenuItem(
                                        text = { Text(stringResource(R.string.forget)) },
                                        onClick = {
                                            menu = false
                                            forgetting = server
                                        },
                                    )
                                }
                            }
                        },
                    ) {
                        Text(server.name)
                    }
                }
            }
        }
    }

    forgetting?.let { server ->
        AlertDialog(
            onDismissRequest = { forgetting = null },
            title = { Text(stringResource(R.string.forget_server_title)) },
            text = { Text(stringResource(R.string.forget_server_message, server.name)) },
            confirmButton = {
                TextButton(onClick = {
                    forgetting = null
                    viewModel.forget(server)
                }) { Text(stringResource(R.string.forget), color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { forgetting = null }) { Text(stringResource(R.string.cancel)) }
            },
        )
    }
}

@Composable
private fun PairServerDialog(
    viewModel: FlickViewModel,
    server: PairedServer?,
    onDismiss: () -> Unit,
    onPaired: (PairedServer) -> Unit,
) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val scope = rememberCoroutineScope()
    val requestLocalNetwork = rememberLocalNetworkRequest()
    var address by rememberSaveable { mutableStateOf(server?.address?.label.orEmpty()) }
    var code by rememberSaveable { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by rememberSaveable { mutableStateOf<String?>(null) }
    val canPair = !busy && address.isNotBlank() && code.length == 6
    val pair: () -> Unit = {
        focus.clearFocus()
        error = null
        busy = true
        requestLocalNetwork {
            scope.launch {
                try {
                    onPaired(viewModel.pair(address, code))
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    error = failure.describeConnection(context)
                } finally {
                    busy = false
                }
            }
        }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        properties = DialogProperties(dismissOnBackPress = !busy, dismissOnClickOutside = !busy),
        title = { Text(stringResource(if (server == null) R.string.add_server else R.string.pair_again)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(stringResource(R.string.pairing_instructions))
                OutlinedTextField(
                    value = address,
                    onValueChange = { address = it.trim() },
                    label = { Text(stringResource(R.string.server_address)) },
                    placeholder = { Text(stringResource(R.string.server_address_placeholder)) },
                    singleLine = true,
                    enabled = !busy,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Next,
                    ),
                    keyboardActions = KeyboardActions(onNext = { focus.moveFocus(FocusDirection.Down) }),
                    modifier = Modifier.fillMaxWidth().testTag("server-address"),
                )
                OutlinedTextField(
                    value = code,
                    onValueChange = { value -> code = value.filter { it in '0'..'9' }.take(6) },
                    label = { Text(stringResource(R.string.pairing_code)) },
                    placeholder = { Text(stringResource(R.string.pairing_code_placeholder)) },
                    singleLine = true,
                    enabled = !busy,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { if (canPair) pair() }),
                    modifier = Modifier.fillMaxWidth().testTag("pairing-code"),
                )
                error?.let {
                    Text(it, color = MaterialTheme.colorScheme.error, modifier = Modifier.testTag("pairing-error"))
                }
                if (busy) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        Text(stringResource(R.string.pairing))
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = pair, enabled = canPair, modifier = Modifier.testTag("pair-server")) {
                Text(stringResource(R.string.pair))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !busy) { Text(stringResource(R.string.cancel)) }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RemoteLibraryScreen(
    viewModel: FlickViewModel,
    server: PairedServer,
    onBack: () -> Unit,
    onPairAgain: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val state = viewModel.libraries[server.id]
    val allowLocalNetwork = rememberLocalNetworkSettings { scope.launch { viewModel.refreshLibrary(server) } }
    LifecycleResumeEffect(server.id, viewModel.pairingRevision) {
        val job = scope.launch { viewModel.refreshLibrary(server) }
        onPauseOrDispose { job.cancel() }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_arrow_back), contentDescription = stringResource(R.string.back))
                    }
                },
                title = { Text(state?.library?.serverName?.ifBlank { null } ?: server.name, maxLines = 1) },
            )
        },
    ) { padding ->
        val library = state?.library
        val client = state?.client
        when {
            state?.error != null -> MessageState(
                title = stringResource(R.string.library_unavailable),
                message = state.error,
                icon = R.drawable.ic_error,
                modifier = Modifier.padding(padding),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    if (state.unpaired) Button(onClick = onPairAgain) { Text(stringResource(R.string.pair_again)) }
                    if (state.localNetwork) Button(onClick = allowLocalNetwork) { Text(stringResource(R.string.allow_access)) }
                    OutlinedButton(onClick = { scope.launch { viewModel.refreshLibrary(server) } }) {
                        Text(stringResource(R.string.retry))
                    }
                }
            }
            library != null && client != null -> PullToRefreshBox(
                isRefreshing = state.refreshing,
                onRefresh = { scope.launch { viewModel.refreshLibrary(server) } },
                modifier = Modifier.padding(padding).fillMaxSize(),
            ) {
                if (library.videos.isEmpty()) {
                    MessageState(
                        title = stringResource(R.string.no_videos),
                        message = stringResource(R.string.no_remote_videos_description),
                        icon = R.drawable.ic_movie,
                    )
                } else {
                    VideoList(viewModel, server, library, client)
                }
            }
            else -> MessageState(
                title = null,
                message = stringResource(R.string.loading_library),
                busy = true,
                modifier = Modifier.padding(padding),
            )
        }
    }
}

@Composable
private fun VideoList(viewModel: FlickViewModel, server: PairedServer, library: RemoteLibrary, client: RemoteClient) {
    val films = library.videos.filter { it.episode == null }
    val shows = library.videos.filter { it.episode != null }
        .groupBy { it.episode!!.show }
        .toSortedMap(String.CASE_INSENSITIVE_ORDER)
    val filmsHeader = stringResource(R.string.section_videos)
    LazyColumn(Modifier.fillMaxSize()) {
        if (films.isNotEmpty()) {
            item(key = "header/films") { SectionHeader(filmsHeader) }
            items(films, key = { it.id }) { RemoteRow(viewModel, server, library, client, it) }
        }
        shows.forEach { (show, episodes) ->
            item(key = "header/show/$show") { SectionHeader(show) }
            items(
                episodes.sortedWith(compareBy({ it.episode!!.season }, { it.episode!!.number })),
                key = { it.id },
            ) { RemoteRow(viewModel, server, library, client, it) }
        }
    }
}

@Composable
private fun RemoteRow(
    viewModel: FlickViewModel,
    server: PairedServer,
    library: RemoteLibrary,
    client: RemoteClient,
    video: RemoteVideo,
) {
    val episode = video.episode
    val detail = when {
        !video.complete -> stringResource(R.string.waiting_for_download)
        episode != null -> stringResource(R.string.episode_detail, episode.season, episode.number)
        video.duration > 0 -> DateUtils.formatElapsedTime(video.duration.toLong())
        else -> null
    }
    VideoRow(
        title = video.title,
        detail = detail,
        progress = viewModel.store.progress(video, server)?.fraction,
        thumbnailKey = Thumbnails.posterKey(client, video),
        loadThumbnail = { Thumbnails.poster(client, video) },
        onClick = { viewModel.playRemote(server, video, library, client) },
        enabled = video.complete,
        modifier = Modifier.testTag("remote-video"),
    )
}
