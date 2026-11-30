import Foundation
import Observation
import Security
import UniformTypeIdentifiers

struct LocalVideo: Identifiable {
    static let extensions = ["mp4", "mov", "m4v", "mpeg", "mpg", "ts", "m2ts", "avi", "mkv", "webm"]
    static let importTypes: [UTType] = [.movie] + extensions.compactMap { UTType(filenameExtension: $0) }

    let url: URL
    var id: String { url.lastPathComponent }
    var title: String { url.deletingPathExtension().lastPathComponent }

    static var directory: URL {
        URL.documentsDirectory.appending(path: "Videos", directoryHint: .isDirectory)
    }

    static func importFile(_ source: URL) throws {
        guard source.isFileURL, extensions.contains(source.pathExtension.lowercased()) else {
            throw LocalError.unsupported
        }
        let access = source.startAccessingSecurityScopedResource()
        defer { if access { source.stopAccessingSecurityScopedResource() } }

        let files = FileManager.default
        try files.createDirectory(at: directory, withIntermediateDirectories: true)
        if source.deletingLastPathComponent().standardizedFileURL == directory.standardizedFileURL { return }

        var coordinatorError: NSError?
        var copyError: Error?
        NSFileCoordinator().coordinate(readingItemAt: source, options: [], error: &coordinatorError) { readable in
            do {
                let stem = source.deletingPathExtension().lastPathComponent
                var destination = directory.appending(path: source.lastPathComponent)
                var suffix = 2
                while files.fileExists(atPath: destination.path) {
                    destination = directory.appending(path: "\(stem) (\(suffix)).\(source.pathExtension)")
                    suffix += 1
                }
                // Publish the file after the copy has completed.
                let staging = directory.appending(path: ".\(UUID().uuidString)")
                defer { try? files.removeItem(at: staging) }
                try files.copyItem(at: readable, to: staging)
                try files.moveItem(at: staging, to: destination)
            } catch {
                copyError = error
            }
        }
        if let error = coordinatorError ?? copyError { throw error }
    }

    enum LocalError: LocalizedError {
        case unsupported

        var errorDescription: String? {
            String(localized: "Choose a video file to import.")
        }
    }
}

struct PairedServer: Codable, Identifiable, Hashable {
    var id = UUID()
    let address: ServerAddress
    var name: String

    func client() throws -> RemoteClient {
        RemoteClient(address: address, token: try PairingKeychain.read(id))
    }
}

private enum PairingKeychain {
    enum KeychainError: LocalizedError {
        case operation(OSStatus)

        var errorDescription: String? {
            switch self {
            case .operation(let status):
                String(localized: "Flick could not access the pairing in Keychain (error \(status)).")
            }
        }
    }

    private static func query(_ id: UUID) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "org.flickplayer.ios.remote",
            kSecAttrAccount as String: id.uuidString
        ]
    }

    static func read(_ id: UUID) throws -> String {
        var attributes = query(id)
        attributes[kSecReturnData as String] = true
        attributes[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(attributes as CFDictionary, &result)
        if status == errSecItemNotFound { throw RemoteError.unpaired }
        guard status == errSecSuccess else { throw KeychainError.operation(status) }
        guard let data = result as? Data, let token = String(data: data, encoding: .utf8) else {
            throw RemoteError.unpaired
        }
        return token
    }

    static func save(_ token: String, for id: UUID) throws {
        var attributes = query(id)
        let values = [
            kSecValueData as String: Data(token.utf8),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ] as [String: Any]
        let update = SecItemUpdate(attributes as CFDictionary, values as CFDictionary)
        if update == errSecItemNotFound {
            attributes.merge(values) { _, new in new }
            let add = SecItemAdd(attributes as CFDictionary, nil)
            guard add == errSecSuccess else { throw KeychainError.operation(add) }
        } else if update != errSecSuccess {
            throw KeychainError.operation(update)
        }
    }

    static func remove(_ id: UUID) throws {
        let status = SecItemDelete(query(id) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw KeychainError.operation(status) }
    }
}

@MainActor @Observable
final class LibraryStore {
    private(set) var localVideos: [LocalVideo] = []
    private(set) var servers: [PairedServer]
    private var positions: [String: PlaybackProgress]
    private let defaults: UserDefaults
    @ObservationIgnored private var progressTasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private var importTask: Task<Void, Error>?

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        servers = defaults.data(forKey: "servers").flatMap { try? JSONDecoder().decode([PairedServer].self, from: $0) } ?? []
        positions = defaults.data(forKey: "positions").flatMap {
            try? JSONDecoder().decode([String: PlaybackProgress].self, from: $0)
        } ?? [:]
        reloadLocal()
    }

    func reloadLocal() {
        let urls = (try? FileManager.default.contentsOfDirectory(
            at: LocalVideo.directory, includingPropertiesForKeys: [.isRegularFileKey], options: [.skipsHiddenFiles]
        )) ?? []
        localVideos = urls.filter {
            LocalVideo.extensions.contains($0.pathExtension.lowercased())
                && (try? $0.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true
        }.map(LocalVideo.init(url:)).sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
    }

    func importVideos(_ urls: [URL]) async throws {
        let previous = importTask
        let task = Task.detached(priority: .userInitiated) {
            _ = await previous?.result
            var firstError: Error?
            for url in urls {
                do { try LocalVideo.importFile(url) }
                catch { if firstError == nil { firstError = error } }
            }
            if let firstError { throw firstError }
        }
        importTask = task
        defer { reloadLocal() }
        try await task.value
    }

    func delete(_ video: LocalVideo) throws {
        try FileManager.default.removeItem(at: video.url)
        positions.removeValue(forKey: localKey(video))
        persistPositions()
        reloadLocal()
    }

    func pair(address: String, code: String) async throws -> PairedServer {
        let address = try ServerAddress(address)
        let client = RemoteClient(address: address)
        let hello = try await client.hello()
        let token = try await client.pair(code: code)
        var server = servers.first { $0.address == address } ?? PairedServer(address: address, name: hello.serverName)
        server.name = hello.serverName
        try PairingKeychain.save(token, for: server.id)
        if let index = servers.firstIndex(where: { $0.id == server.id }) {
            servers[index] = server
        } else {
            servers.append(server)
        }
        defaults.set(try JSONEncoder().encode(servers), forKey: "servers")
        return server
    }

    func forget(_ server: PairedServer) throws {
        try PairingKeychain.remove(server.id)
        servers.removeAll { $0.id == server.id }
        let prefix = "remote/\(server.id)/"
        for key in progressTasks.keys.filter({ $0.hasPrefix(prefix) }) {
            progressTasks.removeValue(forKey: key)?.cancel()
        }
        positions = positions.filter { !$0.key.hasPrefix(prefix) }
        defaults.set(try JSONEncoder().encode(servers), forKey: "servers")
        persistPositions()
    }

    func progress(for video: LocalVideo) -> PlaybackProgress? { positions[localKey(video)] }

    func progress(for video: RemoteVideo, on server: PairedServer) -> PlaybackProgress? {
        let local = positions[remoteKey(video, server)]
        guard let remote = video.resume else { return local }
        guard let local else { return remote }
        if (remote.revision ?? 0) > (local.revision ?? 0), remote.updated >= local.updated {
            return remote
        }
        return local
    }

    func record(_ progress: PlaybackProgress, for video: LocalVideo) {
        positions[localKey(video)] = progress
        persistPositions()
    }

    func record(_ progress: PlaybackProgress, for video: RemoteVideo, on server: PairedServer, client: RemoteClient) {
        let key = remoteKey(video, server)
        var progress = progress
        progress.revision = self.progress(for: video, on: server)?.revision
        positions[key] = progress
        persistPositions()

        let previous = progressTasks[key]
        progressTasks[key] = Task {
            _ = await previous?.result
            guard !Task.isCancelled, servers.contains(where: { $0.id == server.id }),
                  let current = positions[key] else { return }
            // Read the latest saved position after the previous upload. A slow
            // request can skip superseded checkpoints without reordering them.
            guard let saved = try? await client.saveProgress(id: video.id, progress: current),
                  !Task.isCancelled, servers.contains(where: { $0.id == server.id }),
                  positions[key]?.updated == current.updated,
                  positions[key]?.position == current.position,
                  positions[key]?.finished == current.finished else { return }
            positions[key] = saved
            persistPositions()
        }
    }

    private func localKey(_ video: LocalVideo) -> String { "local/\(video.id)" }

    private func remoteKey(_ video: RemoteVideo, _ server: PairedServer) -> String {
        "remote/\(server.id)/\(video.id)"
    }

    private func persistPositions() {
        #if os(tvOS)
        // tvOS keeps only about 500 KB of user defaults. Servers keep their own
        // copy of remote positions, so drop the oldest local ones.
        if positions.count > 1_000 { positions = PlaybackProgress.newest(positions, limit: 1_000) }
        #endif
        defaults.set(try? JSONEncoder().encode(positions), forKey: "positions")
    }
}
