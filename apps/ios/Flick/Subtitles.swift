import Foundation

struct SubtitleTrack: Hashable, Identifiable {
    enum Source: Hashable { case sidecar(UInt), embedded(UInt) }
    let id: Source
    let name: String
    var fileExtension: String

    var path: [String] {
        switch id {
        case .sidecar(let index): [String(index)]
        case .embedded(let track): ["embedded", String(track)]
        }
    }
}

struct SubtitleCues {
    struct Cue: Equatable {
        let start: Double
        let end: Double
        let text: String
    }

    let cues: [Cue]

    enum ParseError: LocalizedError {
        case unsupported

        var errorDescription: String? {
            String(localized: "Flick could not read this subtitle file.")
        }
    }

    init(data: Data, extension fileExtension: String) throws {
        guard let input = String(data: data, encoding: .utf8)
            ?? String(data: data, encoding: .utf16)
            ?? String(data: data, encoding: .windowsCP1252) else {
            throw ParseError.unsupported
        }
        let text = input.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .replacingOccurrences(of: "\u{FEFF}", with: "")
        let lines = text.components(separatedBy: "\n")
        let parsed: [Cue]
        switch fileExtension.lowercased() {
        case "srt", "vtt": parsed = Self.timedText(lines)
        case "ass", "ssa": parsed = Self.ass(lines)
        case "sub": parsed = Self.microDVD(lines)
        default: throw ParseError.unsupported
        }
        cues = parsed.filter { $0.start >= 0 && $0.end > $0.start && !$0.text.isEmpty }
            .sorted { $0.start < $1.start }
        if cues.isEmpty { throw ParseError.unsupported }
    }

    func text(at position: Double) -> String? {
        let text = cues.lazy.prefix { $0.start <= position }.filter { position < $0.end }
            .map(\.text).joined(separator: "\n")
        return text.isEmpty ? nil : text
    }

    private static func timedText(_ lines: [String]) -> [Cue] {
        var cues: [Cue] = []
        var index = lines.startIndex
        while index < lines.endIndex {
            let timing = lines[index].components(separatedBy: "-->")
            index += 1
            guard timing.count == 2, let start = seconds(timing[0]),
                  let end = seconds(timing[1].split(whereSeparator: \.isWhitespace).first ?? "") else { continue }
            let firstLine = index
            while index < lines.endIndex, !lines[index].trimmingCharacters(in: .whitespaces).isEmpty {
                index += 1
            }
            cues.append(Cue(start: start, end: end, text: plainText(lines[firstLine..<index].joined(separator: "\n"))))
        }
        return cues
    }

    private static func ass(_ lines: [String]) -> [Cue] {
        var columns = ["layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text"]
        var inEvents = false
        var cues: [Cue] = []
        for line in lines {
            if line.hasPrefix("[") { inEvents = line.lowercased() == "[events]" }
            guard inEvents else { continue }
            let field = line.split(separator: ":", maxSplits: 1)
            guard field.count == 2 else { continue }
            switch field[0].lowercased() {
            case "format":
                columns = field[1].lowercased().components(separatedBy: ",").map {
                    $0.trimmingCharacters(in: .whitespaces)
                }
            case "dialogue":
                guard columns.last == "text", let startColumn = columns.firstIndex(of: "start"),
                      let endColumn = columns.firstIndex(of: "end") else { continue }
                let values = field[1].split(separator: ",", maxSplits: columns.count - 1, omittingEmptySubsequences: false)
                guard values.count == columns.count, let start = seconds(values[startColumn]),
                      let end = seconds(values[endColumn]), let raw = values.last else { continue }
                let text = raw.replacingOccurrences(of: #"\{[^}]*\}"#, with: "", options: .regularExpression)
                    .replacingOccurrences(of: "\\N", with: "\n")
                    .replacingOccurrences(of: "\\n", with: "\n")
                    .replacingOccurrences(of: "\\h", with: " ")
                cues.append(Cue(start: start, end: end, text: plainText(text)))
            default: break
            }
        }
        return cues
    }

    private static func microDVD(_ lines: [String]) -> [Cue] {
        var fps: Double?
        var cues: [Cue] = []
        for line in lines {
            guard line.hasPrefix("{") else { continue }
            let parts = line.dropFirst().split(separator: "}", maxSplits: 2, omittingEmptySubsequences: false)
            guard parts.count == 3, parts[1].hasPrefix("{"),
                  let start = Double(parts[0]), let end = Double(parts[1].dropFirst()) else { continue }
            if fps == nil, start == end, (0...1).contains(start), let value = Double(parts[2]), (1...240).contains(value) {
                fps = value
            } else if let fps {
                cues.append(Cue(start: start / fps, end: end / fps, text: plainText(
                    parts[2].replacingOccurrences(of: "|", with: "\n")
                        .replacingOccurrences(of: #"\{[^}]*\}"#, with: "", options: .regularExpression)
                )))
            }
        }
        return cues
    }

    private static func seconds(_ time: some StringProtocol) -> Double? {
        let parts = time.trimmingCharacters(in: .whitespaces)
            .replacingOccurrences(of: ",", with: ".").split(separator: ":")
        guard (2...3).contains(parts.count) else { return nil }
        let values = parts.compactMap { Double($0) }
        guard values.count == parts.count, values.allSatisfy({ $0.isFinite && $0 >= 0 }) else { return nil }
        return values.reduce(0) { $0 * 60 + $1 }
    }

    private static func plainText(_ text: String) -> String {
        text.replacingOccurrences(of: "<[^>]*>", with: "", options: .regularExpression)
            .replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&nbsp;", with: " ")
            .replacingOccurrences(of: "&amp;", with: "&")
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
