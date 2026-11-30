package org.flickplayer.android.library

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import androidx.core.net.toUri
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json
import org.flickplayer.android.remote.PlaybackProgress
import org.flickplayer.android.remote.RemoteClient
import org.flickplayer.android.remote.RemoteError
import org.flickplayer.android.remote.RemoteVideo
import org.flickplayer.android.remote.ServerAddress
import java.util.UUID

/** A video on this device that Flick may keep reading, by its document URI. */
@Serializable
data class LocalVideo(val uri: String, val title: String, val addedAt: Long) {
    val key: String get() = "local/$uri"
}

@Serializable
data class PairedServer(val id: String, val address: ServerAddress, val name: String)

/**
 * Local videos, paired servers, and playback positions. Positions are saved
 * here first; remote ones are then sent to their server one at a time per
 * video, so a slow request never lands after a newer one.
 */
class LibraryStore(
    private val context: Context,
    private val vault: TokenVault,
    private val scope: CoroutineScope,
) {
    var localVideos by mutableStateOf<List<LocalVideo>>(emptyList())
        private set

    /** Videos whose document can no longer be opened, by URI. */
    var unavailable by mutableStateOf<Set<String>>(emptySet())
        private set

    var servers by mutableStateOf<List<PairedServer>>(emptyList())
        private set

    private var positions by mutableStateOf<Map<String, PlaybackProgress>>(emptyMap())
    private val progressJobs = mutableMapOf<String, Job>()
    private val library = context.getSharedPreferences("library", Context.MODE_PRIVATE)
    private val local = context.getSharedPreferences("local", Context.MODE_PRIVATE)
    private val json = Json { ignoreUnknownKeys = true; explicitNulls = false }

    init {
        servers = decode(library.getString(SERVERS, null), ListSerializer(PairedServer.serializer())) ?: emptyList()
        positions = decode(library.getString(POSITIONS, null), POSITION_MAP) ?: emptyMap()
        localVideos = decode(local.getString(VIDEOS, null), ListSerializer(LocalVideo.serializer())) ?: emptyList()
    }

    /**
     * Adds documents the person chose. Each is listed only when Flick could
     * keep its read permission; the rest can still play now.
     */
    suspend fun addLocal(uris: List<Uri>): List<LocalVideo> = withContext(Dispatchers.IO) {
        val resolver = context.contentResolver
        val found = uris.map { uri ->
            val kept = try {
                resolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                true
            } catch (_: SecurityException) {
                false
            }
            val video = localVideos.firstOrNull { it.uri == uri.toString() }
                ?: LocalVideo(uri.toString(), title(resolver, uri), System.currentTimeMillis())
            video to kept
        }
        withContext(Dispatchers.Main) {
            val added = found.filter { (video, kept) -> kept && localVideos.none { it.uri == video.uri } }.map { it.first }
            if (added.isNotEmpty()) {
                localVideos = (localVideos + added).sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.title })
                unavailable = unavailable - added.map { it.uri }.toSet()
                persistLocal()
            }
        }
        found.map { it.first }
    }

    /** Checks that each listed document can still be opened. */
    suspend fun refreshLocal() {
        val videos = localVideos
        val missing = withContext(Dispatchers.IO) {
            videos.filterNot { readable(context.contentResolver, it.uri.toUri()) }.map { it.uri }.toSet()
        }
        unavailable = missing
    }

    /** Takes the video off the list. The file itself stays where it is. */
    fun removeLocal(video: LocalVideo) {
        try {
            context.contentResolver.releasePersistableUriPermission(
                video.uri.toUri(),
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        } catch (_: SecurityException) {
            // Already gone.
        }
        localVideos = localVideos.filterNot { it.uri == video.uri }
        unavailable = unavailable - video.uri
        positions = positions - video.key
        persistLocal()
        persistPositions()
    }

    fun client(server: PairedServer): RemoteClient =
        RemoteClient(server.address, vault.read(server.id) ?: throw RemoteError.Unpaired())

    suspend fun pair(addressText: String, code: String): PairedServer {
        val address = ServerAddress.parse(addressText)
        if (code.length != 6 || !code.all { it in '0'..'9' }) throw RemoteError.InvalidCode()
        val client = RemoteClient(address)
        val hello = client.hello()
        val token = client.pair(code)
        val name = hello.serverName.ifBlank { address.label }
        val existing = servers.firstOrNull { it.address == address }
        val server = existing?.copy(name = name) ?: PairedServer(UUID.randomUUID().toString(), address, name)
        withContext(Dispatchers.IO) { vault.save(server.id, token) }
        servers = if (existing != null) servers.map { if (it.id == server.id) server else it } else servers + server
        persistServers()
        return server
    }

    fun forget(server: PairedServer) {
        vault.remove(server.id)
        servers = servers.filterNot { it.id == server.id }
        val prefix = "remote/${server.id}/"
        progressJobs.keys.filter { it.startsWith(prefix) }.forEach { progressJobs.remove(it)?.cancel() }
        positions = positions.filterKeys { !it.startsWith(prefix) }
        persistServers()
        persistPositions()
    }

    fun progress(video: LocalVideo): PlaybackProgress? = positions[video.key]

    fun progress(video: RemoteVideo, server: PairedServer): PlaybackProgress? =
        PlaybackProgress.choose(positions[remoteKey(video, server)], video.resume)

    fun record(progress: PlaybackProgress, video: LocalVideo) {
        positions = positions + (video.key to progress)
        persistPositions()
    }

    fun record(progress: PlaybackProgress, video: RemoteVideo, server: PairedServer, client: RemoteClient) {
        val key = remoteKey(video, server)
        positions = positions + (key to progress.copy(revision = progress(video, server)?.revision))
        persistPositions()

        val previous = progressJobs[key]
        progressJobs[key] = scope.launch {
            previous?.join()
            if (servers.none { it.id == server.id }) return@launch
            // Send the newest saved position. A slow request can skip
            // superseded checkpoints but never reorders them.
            val current = positions[key] ?: return@launch
            val stored = try {
                client.saveProgress(video.id, current)
            } catch (_: RemoteError) {
                return@launch
            }
            val now = positions[key]
            if (servers.any { it.id == server.id } && now != null && now.updated == current.updated &&
                now.position == current.position && now.finished == current.finished
            ) {
                positions = positions + (key to stored)
                persistPositions()
            }
        }
    }

    private fun remoteKey(video: RemoteVideo, server: PairedServer) = "remote/${server.id}/${video.id}"

    private fun persistServers() {
        library.edit { putString(SERVERS, json.encodeToString(ListSerializer(PairedServer.serializer()), servers)) }
    }

    private fun persistPositions() {
        library.edit { putString(POSITIONS, json.encodeToString(POSITION_MAP, positions)) }
    }

    private fun persistLocal() {
        local.edit { putString(VIDEOS, json.encodeToString(ListSerializer(LocalVideo.serializer()), localVideos)) }
    }

    private fun <T> decode(text: String?, serializer: kotlinx.serialization.KSerializer<T>): T? =
        text?.let { runCatching { json.decodeFromString(serializer, it) }.getOrNull() }

    companion object {
        private const val SERVERS = "servers"
        private const val POSITIONS = "positions"
        private const val VIDEOS = "videos"
        private val POSITION_MAP = MapSerializer(String.serializer(), PlaybackProgress.serializer())

        /** The document's display name without its extension. */
        fun title(resolver: ContentResolver, uri: Uri): String {
            val name = try {
                resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                    if (cursor.moveToFirst()) cursor.getString(0) else null
                }
            } catch (_: Exception) {
                null
            } ?: uri.lastPathSegment?.substringAfterLast('/') ?: uri.toString()
            val stem = name.substringBeforeLast('.', name)
            return stem.ifBlank { name }
        }

        private fun readable(resolver: ContentResolver, uri: Uri): Boolean = try {
            resolver.openAssetFileDescriptor(uri, "r")?.use { true } ?: false
        } catch (_: Exception) {
            false
        }
    }
}
