package org.flickplayer.android.remote

import com.sun.net.httpserver.HttpServer
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.Collections

/** A loopback HTTP server that answers with captured flick-serve responses. */
class FixtureServer(private val handler: (Request) -> Reply) : AutoCloseable {
    data class Request(val method: String, val path: String, val query: String?, val headers: Map<String, String>, val body: String)
    data class Reply(val status: Int, val body: ByteArray = ByteArray(0), val headers: Map<String, String> = emptyMap())

    val requests: MutableList<Request> = Collections.synchronizedList(mutableListOf())

    /** An assertion that failed inside [handler]; rethrown by [close] so the test fails on it. */
    @Volatile private var failure: Throwable? = null
    private val server = HttpServer.create(InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0)

    init {
        server.createContext("/") { exchange ->
            val request = Request(
                exchange.requestMethod,
                exchange.requestURI.rawPath,
                exchange.requestURI.rawQuery,
                exchange.requestHeaders.entries.associate { (name, values) -> name.lowercase() to values.joinToString(",") },
                exchange.requestBody.readBytes().decodeToString(),
            )
            requests += request
            val reply = try {
                handler(request)
            } catch (thrown: Throwable) {
                if (failure == null) failure = thrown
                Reply(599)
            }
            reply.headers.forEach { (name, value) -> exchange.responseHeaders.add(name, value) }
            exchange.responseHeaders.add("Content-Type", "application/json")
            exchange.sendResponseHeaders(reply.status, if (reply.body.isEmpty()) -1 else reply.body.size.toLong())
            if (reply.body.isNotEmpty()) exchange.responseBody.use { it.write(reply.body) }
            exchange.close()
        }
        server.start()
    }

    val address: ServerAddress
        get() = ServerAddress("127.0.0.1", server.address.port)

    override fun close() {
        server.stop(0)
        failure?.let { throw it }
    }

    companion object {
        fun fixture(name: String): ByteArray =
            requireNotNull(FixtureServer::class.java.getResourceAsStream("/fixtures/$name")) { "Missing fixture $name" }
                .use { it.readBytes() }
    }
}
