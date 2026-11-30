package org.flickplayer.android.library

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.util.LruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.flickplayer.android.remote.RemoteClient
import org.flickplayer.android.remote.RemoteError
import org.flickplayer.android.remote.RemoteVideo
import kotlin.math.max
import kotlin.math.roundToInt

/** Row thumbnails: a frame of a local video, or the server's poster. Kept in memory only. */
object Thumbnails {
    private const val WIDTH = 320
    private const val HEIGHT = 180

    private val cache = object : LruCache<String, Bitmap>(24 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }

    fun localKey(uri: String) = "local/$uri"

    fun posterKey(client: RemoteClient, video: RemoteVideo) = "poster/${client.address.label}/${video.id}"

    fun cached(key: String): Bitmap? = cache.get(key)

    suspend fun local(context: Context, uri: String): Bitmap? = load(localKey(uri)) {
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(context, Uri.parse(uri))
            val time = 200_000L
            val option = MediaMetadataRetriever.OPTION_CLOSEST_SYNC
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
                retriever.getScaledFrameAtTime(time, option, WIDTH, HEIGHT)
            } else {
                retriever.getFrameAtTime(time, option)?.let(::scaled)
            }
        } catch (_: Exception) {
            null
        } finally {
            try {
                retriever.release()
            } catch (_: Exception) {
                // Nothing to release.
            }
        }
    }

    suspend fun poster(client: RemoteClient, video: RemoteVideo): Bitmap? {
        if (!video.poster) return null
        val bytes = try {
            client.poster(video.id)
        } catch (_: RemoteError) {
            return null
        }
        return load(posterKey(client, video)) {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            var sample = 1
            while (bounds.outWidth / (sample * 2) >= WIDTH && bounds.outHeight / (sample * 2) >= HEIGHT) sample *= 2
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
        }
    }

    private suspend fun load(key: String, make: () -> Bitmap?): Bitmap? {
        cache.get(key)?.let { return it }
        val bitmap = withContext(Dispatchers.IO) { make() } ?: return null
        cache.put(key, bitmap)
        return bitmap
    }

    private fun scaled(bitmap: Bitmap): Bitmap {
        val scale = max(WIDTH.toFloat() / bitmap.width, HEIGHT.toFloat() / bitmap.height).coerceAtMost(1f)
        if (scale >= 1f) return bitmap
        return Bitmap.createScaledBitmap(
            bitmap,
            (bitmap.width * scale).roundToInt().coerceAtLeast(1),
            (bitmap.height * scale).roundToInt().coerceAtLeast(1),
            true,
        )
    }
}
