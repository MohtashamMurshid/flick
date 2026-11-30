package org.flickplayer.android.remote

import kotlinx.serialization.Serializable
import java.net.URI
import java.net.URISyntaxException

/** A Flick server reached over plain HTTP, as the person typed it. */
@Serializable
data class ServerAddress(val host: String, val port: Int) {
    /** `host:port`, with an IPv6 host in brackets. */
    val label: String
        get() = "${if (host.contains(':')) "[$host]" else host}:$port"

    val baseUrl: String
        get() = "http://$label"

    /** Escapes each segment, so an id can never change the path's shape. */
    fun url(segments: List<String>, query: String? = null): String {
        val path = segments.joinToString("/") { segment ->
            if (segment == "." || segment == "..") "%2E".repeat(segment.length) else encodeSegment(segment)
        }
        return "$baseUrl/$path" + (query?.let { "?$it" } ?: "")
    }

    companion object {
        const val DEFAULT_PORT = 47117

        fun parse(input: String): ServerAddress {
            val text = input.trim()
            if (text.isEmpty() || text.any { it.isWhitespace() } || text.endsWith(":")) {
                throw RemoteError.InvalidAddress()
            }
            val address = if (text.lowercase().startsWith("http://")) text else "http://$text"
            val uri = try {
                URI(address)
            } catch (_: URISyntaxException) {
                throw RemoteError.InvalidAddress()
            }
            val host = uri.host
            val path = uri.rawPath
            if (!uri.scheme.equals("http", ignoreCase = true) || host.isNullOrEmpty() ||
                uri.rawUserInfo != null || uri.rawQuery != null || uri.rawFragment != null ||
                !(path.isNullOrEmpty() || path == "/")
            ) {
                throw RemoteError.InvalidAddress()
            }
            val port = if (uri.port == -1) DEFAULT_PORT else uri.port
            if (port !in 1..65535) throw RemoteError.InvalidAddress()
            return ServerAddress(host.removePrefix("[").removeSuffix("]").lowercase(), port)
        }

        private const val UNRESERVED = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~"

        private fun encodeSegment(segment: String): String = buildString {
            for (byte in segment.toByteArray(Charsets.UTF_8)) {
                val char = (byte.toInt() and 0xFF).toChar()
                if (char in UNRESERVED) append(char) else append("%%%02X".format(byte.toInt() and 0xFF))
            }
        }
    }
}
