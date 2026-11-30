package org.flickplayer.android.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.fail
import org.junit.Test

class ServerAddressTest {
    @Test
    fun normalisesWhatThePersonTyped() {
        assertEquals("flick.example:47117", ServerAddress.parse(" HTTP://Flick.Example ").label)
        assertEquals("flick.example:47117", ServerAddress.parse("flick.example/").label)
        assertEquals("100.98.200.69:8000", ServerAddress.parse("100.98.200.69:8000").label)
        val ipv6 = ServerAddress.parse("[FD7A:115C:A1E0::1]:8000")
        assertEquals("fd7a:115c:a1e0::1", ipv6.host)
        assertEquals("[fd7a:115c:a1e0::1]:8000", ipv6.label)
        assertEquals("http://[fd7a:115c:a1e0::1]:8000/v1/hello", ipv6.url(listOf("v1", "hello")))
    }

    @Test
    fun buildsMediaUrlsWithEscapedIds() {
        val client = RemoteClient(ServerAddress.parse("flick.example"))
        assertEquals(
            "http://flick.example:47117/v1/media/abc%2Fdef%20%3F%23",
            client.mediaUrl("abc/def ?#", RemoteQuality.ORIGINAL),
        )
        assertEquals(
            "http://flick.example:47117/v1/media/%C3%A9t%C3%A9",
            client.mediaUrl("été", RemoteQuality.ORIGINAL, audio = 1),
        )
        assertEquals(
            "http://flick.example:47117/v1/hls/xyz/720p/index.m3u8",
            client.mediaUrl("xyz", RemoteQuality.LOW_720),
        )
        assertEquals(
            "http://flick.example:47117/v1/hls/xyz/1080p-high/index.m3u8?audio=1",
            client.mediaUrl("xyz", RemoteQuality.HIGH_1080, audio = 1),
        )
        assertEquals(
            "http://flick.example:47117/v1/hls/xyz/480p/0.m4s",
            client.mediaUrl("xyz", RemoteQuality.DATA_480, file = "0.m4s"),
        )
        assertEquals(
            "http://flick.example:47117/v1/subtitles/x/%2E%2E",
            ServerAddress.parse("flick.example").url(listOf("v1", "subtitles", "x", "..")),
        )
    }

    @Test
    fun rejectsAddressesThatAreNotAPlainHttpServer() {
        for (value in listOf(
            "", " ", "x:0", "x:65536", "host:", "https://host", "a@host:123", "host/x",
            "host#secret", "host?foo", "two words", "http://", "[fd7a::1",
        )) {
            try {
                ServerAddress.parse(value)
                fail("Accepted \"$value\"")
            } catch (_: RemoteError.InvalidAddress) {
            }
        }
    }
}
