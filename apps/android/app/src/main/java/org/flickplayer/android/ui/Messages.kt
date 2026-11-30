package org.flickplayer.android.ui

import android.content.Context
import org.flickplayer.android.R
import org.flickplayer.android.remote.RemoteError
import org.flickplayer.android.remote.SubtitleCues

/**
 * What to tell the person when a server could not be reached, naming Android's
 * local network permission when it is the likely cause.
 */
fun Throwable.describeConnection(context: Context): String =
    if (this is RemoteError.Unavailable && LocalNetwork.blocked(context)) {
        context.getString(R.string.error_local_network)
    } else {
        describe(context)
    }

/** What to tell the person when something fails. */
fun Throwable.describe(context: Context): String = when (this) {
    is RemoteError.InvalidAddress -> context.getString(R.string.error_invalid_address)
    is RemoteError.InvalidCode -> context.getString(R.string.error_invalid_code)
    is RemoteError.Unpaired -> context.getString(R.string.error_unpaired)
    is RemoteError.NoCode -> context.getString(R.string.error_no_code)
    is RemoteError.Throttled -> context.getString(R.string.error_throttled)
    is RemoteError.InvalidResponse -> context.getString(R.string.error_invalid_response)
    is RemoteError.Unavailable -> context.getString(R.string.error_unavailable)
    is RemoteError.ProtocolVersion -> context.getString(R.string.error_protocol_version, version)
    is RemoteError.Server -> serverMessage ?: context.getString(R.string.error_http_status, status)
    is SubtitleCues.UnsupportedException -> context.getString(R.string.error_subtitle_unreadable)
    else -> localizedMessage?.takeIf { it.isNotBlank() } ?: context.getString(R.string.error_unknown)
}
