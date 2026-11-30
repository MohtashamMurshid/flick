package org.flickplayer.android.remote

import org.flickplayer.android.remote.FixtureServer.Companion.fixture
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.fail
import org.junit.Test

class SubtitleCuesTest {
    @Test
    fun readsTheServersSidecarAndExtractedWebVtt() {
        val sidecar = SubtitleCues.parse(fixture("sidecar.srt"), "srt")
        assertNull(sidecar.text(0.2))
        assertEquals("Flick sidecar subtitle", sidecar.text(0.5))
        assertNull(sidecar.text(20.0))

        val embedded = SubtitleCues.parse(fixture("embedded.vtt"), "vtt")
        assertEquals("Embedded English line", embedded.text(10.0))
    }

    @Test
    fun plainTextFromWebVttAndAss() {
        val vtt = "WEBVTT\r\n\r\n00:01.500 --> 00:03.000 align:start\r\n<i>One</i> &amp;\r\nTwo\r\n"
        val cues = SubtitleCues.parse(vtt.toByteArray(), "vtt")
        assertNull(cues.text(1.0))
        assertEquals("One &\nTwo", cues.text(1.5))
        assertNull(cues.text(3.0))

        val ass = "[Script Info]\nTitle: x\n\n[Events]\nFormat: Layer, Start, End, Text\n" +
            "Dialogue: 0,0:00:01.50,0:00:03.00,{\\i1}One, two\\NThree"
        assertEquals("One, two\nThree", SubtitleCues.parse(ass.toByteArray(), "ass").text(2.0))
    }

    @Test
    fun overlappingCuesShowTogether() {
        val srt = "1\n00:00:01,000 --> 00:00:05,000\nFirst\n\n2\n00:00:02,000 --> 00:00:03,000\nSecond\n"
        assertEquals("First\nSecond", SubtitleCues.parse(srt.toByteArray(), "srt").text(2.5))
    }

    @Test
    fun microDvdNeedsItsFrameRateLine() {
        val sub = "{1}{1}25\n{25}{75}First|line\n{100}{125}{y:i}Second"
        val cues = SubtitleCues.parse(sub.toByteArray(), "sub")
        assertEquals("First\nline", cues.text(1.5))
        assertEquals("Second", cues.text(4.5))
        assertUnsupported("{25}{75}No rate".toByteArray(), "sub")
    }

    @Test
    fun legacyEncodings() {
        val windows1252 = "1\n00:00:00,000 --> 00:00:02,000\nCafé\n".toByteArray(Charsets.ISO_8859_1)
        assertEquals("Café", SubtitleCues.parse(windows1252, "srt").text(1.0))
        val utf16 = "﻿1\n00:00:00,000 --> 00:00:02,000\nNaïve\n".toByteArray(Charsets.UTF_16LE)
        assertEquals("Naïve", SubtitleCues.parse(utf16, "srt").text(1.0))
    }

    @Test
    fun rejectsEmptyOrUnknownFiles() {
        assertUnsupported("WEBVTT\n\n".toByteArray(), "vtt")
        assertUnsupported("1\n00:00:02,000 --> 00:00:01,000\nBackwards\n".toByteArray(), "srt")
        assertUnsupported(fixture("sidecar.srt"), "idx")
    }

    private fun assertUnsupported(data: ByteArray, extension: String) {
        try {
            SubtitleCues.parse(data, extension)
            fail("Parsed an unreadable .$extension")
        } catch (_: SubtitleCues.UnsupportedException) {
        }
    }
}
