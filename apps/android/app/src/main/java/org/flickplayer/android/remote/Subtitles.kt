package org.flickplayer.android.remote

import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.Charset
import java.nio.charset.CodingErrorAction

/** A subtitle the server can send: a sidecar file, or a text track extracted as WebVTT. */
data class SubtitleTrack(val source: Source, val name: String, val fileExtension: String) {
    sealed interface Source {
        data class Sidecar(val index: Int) : Source
        data class Embedded(val track: Int) : Source
    }

    val path: List<String>
        get() = when (source) {
            is Source.Sidecar -> listOf(source.index.toString())
            is Source.Embedded -> listOf("embedded", source.track.toString())
        }
}

/**
 * SRT, WebVTT, ASS/SSA, and MicroDVD with a frame-rate line, reduced to
 * plain timed text. Styling and positioning are dropped.
 */
class SubtitleCues private constructor(val cues: List<Cue>) {
    data class Cue(val start: Double, val end: Double, val text: String)

    class UnsupportedException : Exception("Flick could not read this subtitle file.")

    fun text(at: Double): String? {
        val text = cues.asSequence().takeWhile { it.start <= at }.filter { at < it.end }
            .joinToString("\n") { it.text }
        return text.ifEmpty { null }
    }

    companion object {
        fun parse(data: ByteArray, fileExtension: String): SubtitleCues {
            val text = decodeText(data).replace("\r\n", "\n").replace('\r', '\n').replace("\uFEFF", "")
            val lines = text.split('\n')
            val parsed = when (fileExtension.lowercase()) {
                "srt", "vtt" -> timedText(lines)
                "ass", "ssa" -> ass(lines)
                "sub" -> microDvd(lines)
                else -> throw UnsupportedException()
            }
            val cues = parsed.filter { it.start >= 0 && it.end > it.start && it.text.isNotEmpty() }
                .sortedBy { it.start }
            if (cues.isEmpty()) throw UnsupportedException()
            return SubtitleCues(cues)
        }

        /** UTF-16 with a byte-order mark, then strict UTF-8, then Windows-1252. */
        private fun decodeText(data: ByteArray): String {
            if (data.size >= 2) {
                val first = data[0].toInt() and 0xFF
                val second = data[1].toInt() and 0xFF
                if ((first == 0xFE && second == 0xFF) || (first == 0xFF && second == 0xFE)) {
                    return String(data, Charsets.UTF_16)
                }
            }
            return try {
                Charsets.UTF_8.newDecoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT)
                    .decode(ByteBuffer.wrap(data))
                    .toString()
            } catch (_: CharacterCodingException) {
                String(data, Charset.forName("windows-1252"))
            }
        }

        private fun timedText(lines: List<String>): List<Cue> {
            val cues = mutableListOf<Cue>()
            var index = 0
            while (index < lines.size) {
                val timing = lines[index].split("-->")
                index += 1
                if (timing.size != 2) continue
                val start = seconds(timing[0]) ?: continue
                val end = seconds(timing[1].trim().split(Regex("\\s+")).firstOrNull().orEmpty()) ?: continue
                val first = index
                while (index < lines.size && lines[index].isNotBlank()) index += 1
                cues += Cue(start, end, plainText(lines.subList(first, index).joinToString("\n")))
            }
            return cues
        }

        private fun ass(lines: List<String>): List<Cue> {
            var columns = listOf("layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text")
            var inEvents = false
            val cues = mutableListOf<Cue>()
            for (line in lines) {
                if (line.startsWith("[")) inEvents = line.trim().lowercase() == "[events]"
                if (!inEvents) continue
                val field = line.split(":", limit = 2)
                if (field.size != 2) continue
                when (field[0].trim().lowercase()) {
                    "format" -> columns = field[1].lowercase().split(",").map { it.trim() }
                    "dialogue" -> {
                        val startColumn = columns.indexOf("start")
                        val endColumn = columns.indexOf("end")
                        if (columns.lastOrNull() != "text" || startColumn < 0 || endColumn < 0) continue
                        val values = field[1].split(",", limit = columns.size)
                        if (values.size != columns.size) continue
                        val start = seconds(values[startColumn]) ?: continue
                        val end = seconds(values[endColumn]) ?: continue
                        val text = values.last().replace(Regex("\\{[^}]*\\}"), "")
                            .replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ")
                        cues += Cue(start, end, plainText(text))
                    }
                }
            }
            return cues
        }

        private val MICRO_DVD = Regex("^\\{([^}]*)\\}\\{([^}]*)\\}(.*)$")

        private fun microDvd(lines: List<String>): List<Cue> {
            var fps: Double? = null
            val cues = mutableListOf<Cue>()
            for (line in lines) {
                val match = MICRO_DVD.matchEntire(line) ?: continue
                val (startText, endText, body) = match.destructured
                val start = number(startText) ?: continue
                val end = number(endText) ?: continue
                val rate = fps
                if (rate == null) {
                    val value = number(body.trim())
                    if (start == end && start in 0.0..1.0 && value != null && value in 1.0..240.0) fps = value
                } else {
                    val text = body.replace("|", "\n").replace(Regex("\\{[^}]*\\}"), "")
                    cues += Cue(start / rate, end / rate, plainText(text))
                }
            }
            return cues
        }

        private val DECIMAL = Regex("^\\d+(\\.\\d+)?$")

        private fun number(text: String): Double? = if (DECIMAL.matches(text)) text.toDoubleOrNull() else null

        private fun seconds(time: String): Double? {
            val parts = time.trim().replace(',', '.').split(':')
            if (parts.size !in 2..3) return null
            val values = parts.map { number(it) ?: return null }
            return values.fold(0.0) { total, value -> total * 60 + value }
        }

        private fun plainText(text: String): String =
            text.replace(Regex("<[^>]*>"), "")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&nbsp;", " ")
                .replace("&amp;", "&")
                .trim()
    }
}
