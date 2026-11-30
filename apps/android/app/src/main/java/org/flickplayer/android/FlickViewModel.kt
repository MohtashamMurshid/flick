package org.flickplayer.android

import android.app.Application
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.net.toUri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.flickplayer.android.library.LibraryStore
import org.flickplayer.android.library.LocalVideo
import org.flickplayer.android.library.PairedServer
import org.flickplayer.android.playback.PlaybackRequest
import org.flickplayer.android.playback.PlaybackSession
import org.flickplayer.android.remote.RemoteClient
import org.flickplayer.android.remote.RemoteError
import org.flickplayer.android.remote.RemoteLibrary
import org.flickplayer.android.remote.RemoteVideo
import org.flickplayer.android.ui.LocalNetwork
import org.flickplayer.android.ui.describeConnection

/** What a remote library screen shows: the listing, or why there is none. */
data class RemoteLibraryState(
    val library: RemoteLibrary? = null,
    val client: RemoteClient? = null,
    val error: String? = null,
    val unpaired: Boolean = false,
    /** Android's local network permission is missing and probably the cause. */
    val localNetwork: Boolean = false,
    val refreshing: Boolean = false,
)

class FlickViewModel(application: Application) : AndroidViewModel(application) {
    private val app = application as FlickApplication
    val store: LibraryStore get() = app.store

    var playback by mutableStateOf<PlaybackSession?>(null)
        private set

    /** A message for the snackbar, such as a failed import. */
    var notice by mutableStateOf<String?>(null)

    /** Grows with each pairing, so an open library reloads with the new token. */
    var pairingRevision by mutableIntStateOf(0)
        private set

    /** Debug builds only: tests start the app muted. */
    var muted = false

    val libraries = mutableStateMapOf<String, RemoteLibraryState>()

    fun addLocal(uris: List<Uri>) {
        viewModelScope.launch { store.addLocal(uris) }
    }

    /** Opens a video another app handed over, and lists it when its permission can be kept. */
    fun openExternal(uri: Uri) {
        viewModelScope.launch {
            store.addLocal(listOf(uri)).firstOrNull()?.let(::playLocal)
        }
    }

    fun playLocal(video: LocalVideo) {
        play(
            PlaybackRequest(
                video.title,
                PlaybackRequest.Source.Local(video.uri.toUri()),
                store.progress(video)?.resumePosition ?: 0.0,
            ) { store.record(it, video) },
        )
    }

    fun playRemote(server: PairedServer, video: RemoteVideo, library: RemoteLibrary, client: RemoteClient) {
        play(
            PlaybackRequest(
                video.title,
                PlaybackRequest.Source.Remote(client, video, library.playbackQualities),
                store.progress(video, server)?.resumePosition ?: 0.0,
            ) { store.record(it, video, server, client) },
        )
    }

    fun closePlayback() {
        playback?.close()
        playback = null
    }

    suspend fun pair(address: String, code: String): PairedServer {
        val server = store.pair(address, code)
        pairingRevision += 1
        return server
    }

    fun forget(server: PairedServer) {
        store.forget(server)
        libraries.remove(server.id)
    }

    suspend fun refreshLibrary(server: PairedServer) {
        val current = libraries[server.id] ?: RemoteLibraryState()
        libraries[server.id] = current.copy(refreshing = true)
        libraries[server.id] = try {
            val client = withContext(Dispatchers.IO) { store.client(server) }
            RemoteLibraryState(library = client.library(), client = client)
        } catch (cancelled: CancellationException) {
            libraries[server.id] = current.copy(refreshing = false)
            throw cancelled
        } catch (failure: Exception) {
            RemoteLibraryState(
                error = failure.describeConnection(app),
                unpaired = failure is RemoteError.Unpaired,
                localNetwork = failure is RemoteError.Unavailable && LocalNetwork.blocked(app),
            )
        }
    }

    private fun play(request: PlaybackRequest) {
        playback?.close()
        playback = PlaybackSession(app, request, muted).also { it.start() }
    }

    override fun onCleared() {
        closePlayback()
    }
}
