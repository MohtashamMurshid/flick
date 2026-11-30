package org.flickplayer.android.remote

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlin.math.min

/** Quality tiers in `crates/flick-remote/src/protocol.rs`. Original is the file itself. */
enum class RemoteQuality(val wire: String) {
    ORIGINAL("original"),
    HIGH_1080("1080p-high"),
    STANDARD_1080("1080p"),
    LOW_720("720p"),
    DATA_480("480p");

    companion object {
        fun fromWire(value: String): RemoteQuality? = entries.firstOrNull { it.wire == value }
    }
}

@Serializable
data class RemoteHello(
    @SerialName("protocol") val version: Int,
    @SerialName("server_name") val serverName: String = "",
    @SerialName("pairing_open") val pairingOpen: Boolean = false,
)

@Serializable
data class RemoteLibrary(
    @SerialName("protocol") val version: Int,
    @SerialName("server_name") val serverName: String = "",
    val qualities: List<String> = emptyList(),
    val videos: List<RemoteVideo> = emptyList(),
) {
    /** Original first, then the transcode tiers this Flick knows, in the server's order. */
    val playbackQualities: List<RemoteQuality>
        get() = listOf(RemoteQuality.ORIGINAL) +
            qualities.mapNotNull(RemoteQuality::fromWire).filter { it != RemoteQuality.ORIGINAL }.distinct()
}

@Serializable
data class RemoteVideo(
    val id: String,
    val title: String,
    @SerialName("file_name") val fileName: String = "",
    val duration: Double = 0.0,
    val episode: Episode? = null,
    val complete: Boolean = true,
    val poster: Boolean = false,
    val subtitles: List<Sidecar> = emptyList(),
    @SerialName("embedded_subtitles") val embeddedSubtitles: List<EmbeddedSubtitle> = emptyList(),
    @SerialName("audio_tracks") val audioTracks: List<AudioTrack> = emptyList(),
    val resume: PlaybackProgress? = null,
) {
    @Serializable
    data class Episode(val show: String, val season: Int, val number: Int)

    @Serializable
    data class Sidecar(val index: Int, @SerialName("file_name") val fileName: String, val language: String? = null)

    @Serializable
    data class EmbeddedSubtitle(
        val track: Int,
        val language: String? = null,
        val title: String? = null,
        val text: Boolean = false,
    )

    @Serializable
    data class AudioTrack(
        val track: Int,
        val language: String? = null,
        val title: String? = null,
        val channels: Int = 0,
    )
}

/** `PUT /v1/progress/{id}` and `resume` in listings. Seconds, and Unix seconds for `updated`. */
@Serializable
data class PlaybackProgress(
    val position: Double,
    val duration: Double,
    val finished: Boolean,
    val updated: Long,
    /** Set by the server; grows with each save it accepts. Null before the first sync. */
    val revision: Long? = null,
) {
    val resumePosition: Double
        get() = if (finished) 0.0 else position

    /** How far through the video, for a progress bar; null once finished or unknown. */
    val fraction: Float?
        get() = if (finished || position <= 0 || duration <= 0) null else min(position / duration, 1.0).toFloat()

    companion object {
        /**
         * The position to show for a remote video. The server's copy wins only
         * when it has a newer revision and is not older than this device's.
         */
        fun choose(local: PlaybackProgress?, remote: PlaybackProgress?): PlaybackProgress? {
            if (remote == null) return local
            if (local == null) return remote
            return if ((remote.revision ?: 0) > (local.revision ?: 0) && remote.updated >= local.updated) remote else local
        }
    }
}

@Serializable
internal data class PairRequest(val code: String)

@Serializable
internal data class PairReply(val pairing: String)

@Serializable
internal data class ErrorBody(val message: String)
