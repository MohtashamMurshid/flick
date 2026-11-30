package org.flickplayer.android.remote

/** Every way talking to a Flick server can fail, as the person should hear it. */
sealed class RemoteError(message: String? = null) : Exception(message) {
    class InvalidAddress : RemoteError()
    class InvalidCode : RemoteError()

    /** The token is missing, unreadable, or no longer accepted. */
    class Unpaired : RemoteError()

    /** No pairing code is open on the server. */
    class NoCode : RemoteError()
    class Throttled : RemoteError()
    class InvalidResponse : RemoteError()
    class Unavailable : RemoteError()
    class ProtocolVersion(val version: Int) : RemoteError()

    /** Any other HTTP failure, with the server's own message when it sent one. */
    class Server(val status: Int, val serverMessage: String?) : RemoteError(serverMessage)
}
