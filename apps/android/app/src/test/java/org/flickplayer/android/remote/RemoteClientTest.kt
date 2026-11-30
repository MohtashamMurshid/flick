package org.flickplayer.android.remote

import kotlinx.coroutines.test.runTest
import okhttp3.Request
import org.flickplayer.android.remote.FixtureServer.Companion.fixture
import org.flickplayer.android.remote.FixtureServer.Reply
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.net.ServerSocket

/** The JSON comes from a loopback flick-serve run, with the token and port replaced. */
class RemoteClientTest {
    @Test
    fun decodesCapturedHelloAndLibrary() = runTest {
        FixtureServer { request ->
            when (request.path) {
                "/v1/hello" -> Reply(200, fixture("hello.json"))
                "/v1/library" -> {
                    assertEquals("Bearer fixture-token", request.headers["authorization"])
                    Reply(200, fixture("library.json"))
                }
                else -> Reply(404)
            }
        }.use { server ->
            val client = RemoteClient(server.address, "fixture-token")
            val hello = client.hello()
            assertEquals(1, hello.version)
            assertEquals("Flick Android Verification", hello.serverName)
            assertTrue(hello.pairingOpen)

            val library = client.library()
            assertEquals(RemoteQuality.entries.toList(), library.playbackQualities)
            assertEquals(2, library.videos.size)

            val episode = library.videos.first { it.episode != null }
            assertEquals(RemoteVideo.Episode("Flick Test", 1, 2), episode.episode)
            assertEquals(24.0, episode.duration, 0.0)
            assertTrue(episode.complete)
            assertFalse(episode.poster)
            assertEquals("Flick Test S01E02.en.srt", episode.subtitles.single().fileName)
            assertNull(episode.resume)

            val film = library.videos.first { it.episode == null }
            assertEquals("Generated Film.mkv", film.title)
            assertEquals(listOf("eng", "fra"), film.audioTracks.map { it.language })
            assertTrue(film.embeddedSubtitles.single().text)
        }
    }

    @Test
    fun pairingSendsAsciiDigitsWithoutATokenAndReturnsTheToken() = runTest {
        FixtureServer { request ->
            assertEquals("POST", request.method)
            assertEquals("/v1/pair", request.path)
            assertNull(request.headers["authorization"])
            assertEquals("""{"code":"012345"}""", request.body)
            Reply(200, fixture("pair-success.json"))
        }.use { server ->
            val client = RemoteClient(server.address)
            assertEquals("a".repeat(64), client.pair("012345"))
            for (code in listOf("٠١٢٣٤٥", "12345", "1234567", "12a456")) {
                try {
                    client.pair(code)
                    fail("Expected an invalid code for $code")
                } catch (_: RemoteError.InvalidCode) {
                }
            }
            assertEquals(1, server.requests.size)
        }
    }

    @Test
    fun pairingAndAuthorizationErrorsFromCapturedResponses() = runTest {
        FixtureServer { Reply(403, fixture("pair-wrong.json")) }.use { server ->
            try {
                RemoteClient(server.address).pair("012345")
                fail("Expected a wrong-code response")
            } catch (error: RemoteError.Server) {
                assertEquals(403, error.status)
                assertTrue(error.serverMessage!!.contains("4 attempts left"))
            }
        }
        FixtureServer { Reply(404, fixture("pair-closed.json")) }.use { server ->
            expect<RemoteError.NoCode> { RemoteClient(server.address).pair("012345") }
            // Outside pairing, a 404 keeps the server's message.
            val error = expect<RemoteError.Server> { RemoteClient(server.address, "t").library() }
            assertEquals(404, error.status)
            assertTrue(error.serverMessage!!.startsWith("No pairing code is open"))
        }
        FixtureServer { Reply(401, fixture("library-unpaired.json")) }.use { server ->
            expect<RemoteError.Unpaired> { RemoteClient(server.address, "expired").library() }
        }
        FixtureServer { Reply(429, """{"message":"Too many requests"}""".toByteArray()) }.use { server ->
            expect<RemoteError.Throttled> { RemoteClient(server.address).hello() }
        }
        FixtureServer { Reply(500, "not json".toByteArray()) }.use { server ->
            val error = expect<RemoteError.Server> { RemoteClient(server.address).hello() }
            assertEquals(500, error.status)
            assertNull(error.serverMessage)
        }
    }

    @Test
    fun rejectsOtherProtocolVersionsAndMalformedReplies() = runTest {
        FixtureServer { request ->
            when (request.path) {
                "/v1/hello" -> Reply(200, """{"protocol":2,"server_name":"Future","pairing_open":false}""".toByteArray())
                "/v1/library" -> Reply(200, "<html>".toByteArray())
                else -> Reply(200, """{"pairing":"flick-remote://box:47117/#abc"}""".toByteArray())
            }
        }.use { server ->
            val client = RemoteClient(server.address, "t")
            assertEquals(2, expect<RemoteError.ProtocolVersion> { client.hello() }.version)
            expect<RemoteError.InvalidResponse> { client.library() }
            expect<RemoteError.InvalidResponse> { client.pair("123456") }
        }
    }

    @Test
    fun pairingStringsAreChecked() {
        val token = "A".repeat(64)
        assertEquals("a".repeat(64), RemoteClient.pairingToken("flick-remote://100.98.200.69:47117/#$token"))
        assertEquals("a".repeat(64), RemoteClient.pairingToken("flick-remote://[fd7a::1]:1/#$token"))
        for (bad in listOf(
            "http://box:47117/#$token",
            "flick-remote://box/#$token",
            "flick-remote://box:0/#$token",
            "flick-remote://box:47117/x#$token",
            "flick-remote://user@box:47117/#$token",
            "flick-remote://box:47117/?t=1#$token",
            "flick-remote://box:47117/#${"g".repeat(64)}",
            "flick-remote://box:47117/#${token.drop(1)}",
        )) {
            try {
                RemoteClient.pairingToken(bad)
                fail("Accepted $bad")
            } catch (_: RemoteError.InvalidResponse) {
            }
        }
    }

    @Test
    fun anUnreachableServerIsUnavailable() = runTest {
        val port = ServerSocket(0).use { it.localPort }
        expect<RemoteError.Unavailable> { RemoteClient(ServerAddress("127.0.0.1", port)).hello() }
    }

    @Test
    fun redirectsAreNotFollowed() = runTest {
        FixtureServer { request ->
            if (request.path == "/v1/hello") Reply(302, headers = mapOf("Location" to "/elsewhere")) else Reply(200, fixture("hello.json"))
        }.use { server ->
            assertEquals(302, expect<RemoteError.Server> { RemoteClient(server.address, "t").hello() }.status)
            assertEquals(listOf("/v1/hello"), server.requests.map { it.path })
        }
    }

    @Test
    fun savesProgressAndReadsTheStoredRevision() = runTest {
        FixtureServer { request ->
            assertEquals("PUT", request.method)
            assertEquals("/v1/progress/abc", request.path)
            assertEquals("Bearer t", request.headers["authorization"])
            assertEquals("""{"position":12.5,"duration":24.0,"finished":false,"updated":0}""", request.body)
            Reply(200, fixture("progress.json"))
        }.use { server ->
            val stored = RemoteClient(server.address, "t").saveProgress("abc", PlaybackProgress(12.5, 24.0, false, 0))
            assertEquals(12.5, stored.position, 0.0)
            assertEquals(1L, stored.revision)
            assertTrue(stored.updated > 0)
        }
    }

    @Test
    fun mediaRequestsCarryTheTokenOnlyToTheirServer() {
        FixtureServer { Reply(200) }.use { paired ->
            FixtureServer { Reply(200) }.use { other ->
                val calls = RemoteClient(paired.address, "secret").mediaCallFactory()
                calls.newCall(Request.Builder().url(paired.address.url(listOf("v1", "media", "x"))).build()).execute().close()
                calls.newCall(Request.Builder().url(other.address.url(listOf("v1", "media", "x"))).build()).execute().close()
                assertEquals("Bearer secret", paired.requests.single().headers["authorization"])
                assertNull(other.requests.single().headers["authorization"])
            }
        }
    }

    private suspend inline fun <reified T : RemoteError> expect(crossinline block: suspend () -> Unit): T {
        try {
            block()
        } catch (error: RemoteError) {
            if (error is T) return error
            throw AssertionError("Expected ${T::class.simpleName}, got $error", error)
        }
        throw AssertionError("Expected ${T::class.simpleName}")
    }
}
