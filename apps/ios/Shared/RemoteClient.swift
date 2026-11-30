import Foundation

struct ServerAddress: Codable, Hashable {
    let baseURL: URL

    init(_ input: String) throws {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        let address = text.lowercased().hasPrefix("http://") ? text : "http://" + text
        guard !text.isEmpty, !text.contains(where: \.isWhitespace),
              var parts = URLComponents(string: address),
              parts.scheme?.lowercased() == "http", let host = parts.host, !host.isEmpty,
              parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil,
              parts.path.isEmpty || parts.path == "/", !text.hasSuffix(":"),
              (1...65535).contains(parts.port ?? 47117) else {
            throw RemoteError.invalidAddress
        }
        parts.scheme = "http"
        parts.host = host.lowercased()
        parts.port = parts.port ?? 47117
        parts.path = ""
        guard let url = parts.url else { throw RemoteError.invalidAddress }
        baseURL = url
    }

    var label: String {
        String(baseURL.absoluteString.dropFirst("http://".count))
    }

    func url(_ segments: [String]) -> URL {
        let unreserved = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~")
        var parts = URLComponents()
        parts.percentEncodedPath = "/" + segments.map { segment in
            if segment == "." || segment == ".." {
                return String(repeating: "%2E", count: segment.count)
            }
            return segment.addingPercentEncoding(withAllowedCharacters: unreserved) ?? ""
        }.joined(separator: "/")
        // The base is validated at entry and each path segment is escaped above.
        return parts.url(relativeTo: baseURL)!.absoluteURL
    }
}

enum RemoteQuality: String, Codable, Hashable, Identifiable {
    case original, high1080 = "1080p-high", standard1080 = "1080p", low720 = "720p", data480 = "480p"

    var id: Self { self }

    var label: String {
        switch self {
        case .original: String(localized: "Original")
        case .high1080: String(localized: "1080p High")
        case .standard1080: "1080p"
        case .low720: "720p"
        case .data480: "480p"
        }
    }
}

struct RemoteHello: Decodable {
    let version: Int
    let serverName: String
    let pairingOpen: Bool

    enum CodingKeys: String, CodingKey {
        case version = "protocol"
        case serverName, pairingOpen
    }
}

struct RemoteLibrary: Decodable {
    let version: Int
    let serverName: String
    let qualities: [String]
    let videos: [RemoteVideo]

    var playbackQualities: [RemoteQuality] {
        [.original] + qualities.compactMap(RemoteQuality.init(rawValue:)).filter { $0 != .original }
    }

    enum CodingKeys: String, CodingKey {
        case version = "protocol"
        case serverName, qualities, videos
    }
}

struct RemoteVideo: Decodable, Identifiable {
    struct Episode: Decodable {
        let show: String
        let season: Int
        let number: Int
    }

    struct Sidecar: Decodable, Identifiable {
        let index: UInt
        let fileName: String

        var id: UInt { index }
    }

    struct EmbeddedSubtitle: Decodable {
        let track: UInt
        let language: String?
        let title: String?
        let text: Bool
    }

    let id: String
    let title: String
    let duration: Double
    let episode: Episode?
    let complete: Bool
    let poster: Bool
    let subtitles: [Sidecar]
    let embeddedSubtitles: [EmbeddedSubtitle]?
    let resume: PlaybackProgress?

    /// The line shown under the title in a library.
    var detail: String? {
        if !complete { return String(localized: "Waiting for server download") }
        if let episode {
            return String(localized: "Season \(episode.season), Episode \(episode.number)")
        }
        if duration > 0 {
            return Duration.seconds(duration).formatted(.time(pattern: .hourMinuteSecond))
        }
        return nil
    }
}

extension RemoteLibrary {
    struct Show: Identifiable {
        let name: String
        let episodes: [RemoteVideo]

        var id: String { name }
    }

    /// Videos that are not episodes, in the server's order.
    var films: [RemoteVideo] { videos.filter { $0.episode == nil } }

    /// Episodes grouped by show. Shows sort as Finder does; episodes by season, then number.
    var shows: [Show] {
        Dictionary(grouping: videos.filter { $0.episode != nil }) { $0.episode?.show ?? "" }
            .sorted { $0.key.localizedStandardCompare($1.key) == .orderedAscending }
            .map { name, episodes in
                Show(name: name, episodes: episodes.sorted {
                    ($0.episode?.season ?? 0, $0.episode?.number ?? 0) < ($1.episode?.season ?? 0, $1.episode?.number ?? 0)
                })
            }
    }
}

struct PlaybackProgress: Codable {
    let position: Double
    let duration: Double
    let finished: Bool
    let updated: UInt64
    var revision: UInt64?

    var resumePosition: Double { finished ? 0 : position }

    var fraction: Double? {
        guard !finished, position > 0, duration > 0 else { return nil }
        return min(position / duration, 1)
    }

    /// The most recently updated positions, at most `limit` of them.
    static func newest(_ positions: [String: PlaybackProgress], limit: Int) -> [String: PlaybackProgress] {
        guard positions.count > limit else { return positions }
        let kept = positions.sorted { ($0.value.updated, $0.key) > ($1.value.updated, $1.key) }.prefix(limit)
        return Dictionary(uniqueKeysWithValues: kept.map { ($0.key, $0.value) })
    }
}

enum RemoteError: LocalizedError {
    case invalidAddress, invalidCode, unpaired, noCode, throttled, invalidResponse, unavailable
    case protocolVersion(Int)
    case server(Int, String?)

    var errorDescription: String? {
        switch self {
        case .invalidAddress: String(localized: "Enter a server address, such as flick.local:47117.")
        case .invalidCode: String(localized: "Enter the six-digit code shown on the server.")
        case .unpaired: String(localized: "Pair this server again. Its token is missing or no longer valid.")
        case .noCode: String(localized: "Open a new pairing code on the server and try again.")
        case .throttled: String(localized: "Too many requests. Wait a moment and try again.")
        case .invalidResponse: String(localized: "The server did not return a valid Flick response.")
        case .unavailable: String(localized: "Could not reach the server. Check its address, network and Local Network access.")
        case .protocolVersion(let version): String(localized: "Flick protocol version \(version) is unsupported. Update Flick on both devices.")
        case .server(let status, let message): message ?? String(localized: "The server returned HTTP \(status).")
        }
    }
}

class NoRedirects: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }
}

struct RemoteClient {
    let address: ServerAddress
    var token: String? = nil
    var session: URLSession = Self.session

    private static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 60
        config.httpShouldSetCookies = false
        return URLSession(configuration: config, delegate: NoRedirects(), delegateQueue: nil)
    }()

    func hello() async throws -> RemoteHello {
        let hello = try Self.decode(RemoteHello.self, from: await send(["hello"]))
        try Self.checkVersion(hello.version)
        return hello
    }

    func pair(code: String) async throws -> String {
        struct Request: Encodable { let code: String }
        struct Reply: Decodable { let pairing: String }

        guard code.utf8.count == 6, code.utf8.allSatisfy({ (48...57).contains($0) }) else {
            throw RemoteError.invalidCode
        }
        let data = try await send(["pair"], method: "POST", body: JSONEncoder().encode(Request(code: code)), pairing: true)
        let reply = try Self.decode(Reply.self, from: data)
        guard let parts = URLComponents(string: reply.pairing), parts.scheme == "flick-remote",
              let advertised = parts.host, !advertised.isEmpty, let port = parts.port,
              (1...65535).contains(port), parts.path == "/", parts.user == nil,
              parts.password == nil, parts.query == nil,
              let token = parts.fragment, token.utf8.count == 64,
              token.utf8.allSatisfy({ (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) }) else {
            throw RemoteError.invalidResponse
        }
        // The server advertises its bind IP. Keep the address the user reached it at.
        return token.lowercased()
    }

    func library() async throws -> RemoteLibrary {
        let library = try Self.decode(RemoteLibrary.self, from: await send(["library"]))
        try Self.checkVersion(library.version)
        return library
    }

    func poster(id: String) async throws -> Data {
        try await send(["poster", id])
    }

    func subtitle(id: String, track: SubtitleTrack) async throws -> Data {
        try await send(["subtitles", id] + track.path)
    }

    func saveProgress(id: String, progress: PlaybackProgress) async throws -> PlaybackProgress {
        try Self.decode(PlaybackProgress.self, from: await send(
            ["progress", id], method: "PUT", body: JSONEncoder().encode(progress)
        ))
    }

    func mediaURL(id: String, quality: RemoteQuality, file: String = "index.m3u8") -> URL {
        address.url(quality == .original ? ["v1", "media", id] : ["v1", "hls", id, quality.rawValue, file])
    }

    private func send(
        _ path: [String], method: String = "GET", body: Data? = nil, pairing: Bool = false
    ) async throws -> Data {
        var request = URLRequest(url: address.url(["v1"] + path))
        request.httpMethod = method
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await session.data(for: request)
        } catch let error as URLError {
            if error.code == .cancelled { throw CancellationError() }
            throw RemoteError.unavailable
        }
        guard let http = response as? HTTPURLResponse else { throw RemoteError.invalidResponse }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.responseError(status: http.statusCode, data: data, pairing: pairing)
        }
        return data
    }

    static func responseError(status: Int, data: Data = Data(), pairing: Bool = false) -> RemoteError {
        struct ErrorBody: Decodable { let message: String }
        switch status {
        case 401: return .unpaired
        case 404 where pairing: return .noCode
        case 429: return .throttled
        default: return .server(status, (try? JSONDecoder().decode(ErrorBody.self, from: data))?.message)
        }
    }

    private static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        do {
            return try decoder.decode(type, from: data)
        } catch {
            throw RemoteError.invalidResponse
        }
    }

    private static func checkVersion(_ version: Int) throws {
        guard version == 1 else { throw RemoteError.protocolVersion(version) }
    }
}
