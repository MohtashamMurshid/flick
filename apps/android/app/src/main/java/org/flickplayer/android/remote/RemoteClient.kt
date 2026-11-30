package org.flickplayer.android.remote

import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import java.io.IOException
import java.net.URI
import java.net.URISyntaxException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** HTTP settings shared by every request: no redirects, no cookies, short timeouts. */
object Http {
    val client: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .followRedirects(false)
            .followSslRedirects(false)
            .connectTimeout(12, TimeUnit.SECONDS)
            .readTimeout(12, TimeUnit.SECONDS)
            .writeTimeout(12, TimeUnit.SECONDS)
            .callTimeout(60, TimeUnit.SECONDS)
            .build()
    }

    internal val json = Json {
        ignoreUnknownKeys = true
        explicitNulls = false
    }
}

/**
 * The `/v1` routes of `crates/flick-remote`. Without a token it can only say
 * hello and pair; with one it lists, plays, and saves progress.
 */
class RemoteClient(
    val address: ServerAddress,
    val token: String? = null,
    private val http: OkHttpClient = Http.client,
) {
    suspend fun hello(): RemoteHello {
        val hello = decode<RemoteHello>(send(listOf("hello")))
        checkVersion(hello.version)
        return hello
    }

    /** Trades a six-digit code for the server's token. */
    suspend fun pair(code: String): String {
        if (code.length != 6 || !code.all { it in '0'..'9' }) throw RemoteError.InvalidCode()
        val body = Http.json.encodeToString(PairRequest.serializer(), PairRequest(code))
        val reply = decode<PairReply>(send(listOf("pair"), method = "POST", body = body, pairing = true))
        // The server advertises its bind address. Keep the address the person reached it at.
        return pairingToken(reply.pairing)
    }

    suspend fun library(): RemoteLibrary {
        val library = decode<RemoteLibrary>(send(listOf("library")))
        checkVersion(library.version)
        return library
    }

    suspend fun poster(id: String): ByteArray = send(listOf("poster", id))

    suspend fun subtitle(id: String, track: SubtitleTrack): ByteArray = send(listOf("subtitles", id) + track.path)

    suspend fun saveProgress(id: String, progress: PlaybackProgress): PlaybackProgress {
        val body = Http.json.encodeToString(PlaybackProgress.serializer(), progress)
        return decode(send(listOf("progress", id), method = "PUT", body = body))
    }

    /** The file itself at Original; otherwise a file of the tier's HLS stream. */
    fun mediaUrl(id: String, quality: RemoteQuality, file: String = "index.m3u8", audio: Int? = null): String =
        if (quality == RemoteQuality.ORIGINAL) {
            address.url(listOf("v1", "media", id))
        } else {
            address.url(listOf("v1", "hls", id, quality.wire, file), audio?.let { "audio=$it" })
        }

    /**
     * For the player's own requests: the same settings, longer reads, and the
     * token added only to requests for this server.
     */
    fun mediaCallFactory(): Call.Factory {
        val origin = address.baseUrl.toHttpUrl()
        return http.newBuilder()
            .readTimeout(60, TimeUnit.SECONDS)
            .callTimeout(0, TimeUnit.SECONDS)
            .addInterceptor { chain ->
                val request = chain.request()
                val sameServer = request.url.host == origin.host && request.url.port == origin.port
                chain.proceed(
                    if (token != null && sameServer) {
                        request.newBuilder().header("Authorization", "Bearer $token").build()
                    } else {
                        request
                    },
                )
            }
            .build()
    }

    private suspend fun send(
        path: List<String>,
        method: String = "GET",
        body: String? = null,
        pairing: Boolean = false,
    ): ByteArray {
        val request = Request.Builder()
            .url(address.url(listOf("v1") + path))
            .method(method, body?.toRequestBody(JSON))
            .apply { token?.let { header("Authorization", "Bearer $it") } }
            .build()
        val response = try {
            http.newCall(request).await()
        } catch (_: IOException) {
            throw RemoteError.Unavailable()
        }
        response.use {
            val bytes = try {
                it.body.bytes()
            } catch (_: IOException) {
                throw RemoteError.Unavailable()
            }
            if (it.code !in 200..299) throw responseError(it.code, bytes, pairing)
            return bytes
        }
    }

    private inline fun <reified T> decode(bytes: ByteArray): T = try {
        Http.json.decodeFromString<T>(bytes.decodeToString())
    } catch (_: SerializationException) {
        throw RemoteError.InvalidResponse()
    } catch (_: IllegalArgumentException) {
        throw RemoteError.InvalidResponse()
    }

    companion object {
        const val PROTOCOL_VERSION = 1
        private val JSON = "application/json".toMediaType()
        private val HEX = ('0'..'9') + ('a'..'f') + ('A'..'F')

        fun responseError(status: Int, body: ByteArray = ByteArray(0), pairing: Boolean = false): RemoteError =
            when {
                status == 401 -> RemoteError.Unpaired()
                status == 404 && pairing -> RemoteError.NoCode()
                status == 429 -> RemoteError.Throttled()
                else -> RemoteError.Server(status, serverMessage(body))
            }

        fun serverMessage(body: ByteArray): String? = try {
            Http.json.decodeFromString<ErrorBody>(body.decodeToString()).message.takeIf { it.isNotBlank() }
        } catch (_: SerializationException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }

        /** Checks `flick-remote://host:port/#token` and returns the lowercase token. */
        fun pairingToken(pairing: String): String {
            val uri = try {
                URI(pairing)
            } catch (_: URISyntaxException) {
                throw RemoteError.InvalidResponse()
            }
            val token = uri.rawFragment
            if (uri.scheme != "flick-remote" || uri.host.isNullOrEmpty() || uri.port !in 1..65535 ||
                uri.rawPath != "/" || uri.rawUserInfo != null || uri.rawQuery != null ||
                token == null || token.length != 64 || !token.all { it in HEX }
            ) {
                throw RemoteError.InvalidResponse()
            }
            return token.lowercase()
        }

        private fun checkVersion(version: Int) {
            if (version != PROTOCOL_VERSION) throw RemoteError.ProtocolVersion(version)
        }
    }
}

private suspend fun Call.await(): Response = suspendCancellableCoroutine { continuation ->
    continuation.invokeOnCancellation { cancel() }
    enqueue(
        object : Callback {
            override fun onResponse(call: Call, response: Response) {
                continuation.resume(response) { _, value, _ -> value.close() }
            }

            override fun onFailure(call: Call, e: IOException) {
                if (!continuation.isCancelled) continuation.resumeWithException(e)
            }
        },
    )
}
