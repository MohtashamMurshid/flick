import AVFoundation
import SwiftUI
import UIKit

/// A server's films and shows as focusable grids of poster cards.
struct TVLibraryView: View {
    @Environment(\.scenePhase) private var scenePhase
    let server: PairedServer
    let store: LibraryStore
    let pairingRevision: Int
    let play: (PlaybackRequest) -> Void
    let pairAgain: () -> Void
    @State private var library: RemoteLibrary?
    @State private var client: RemoteClient?
    @State private var error: String?
    @State private var unpaired = false

    var body: some View {
        Group {
            if let error {
                ContentUnavailableView {
                    Label("Library Unavailable", systemImage: "exclamationmark.circle")
                } description: {
                    Text(error)
                } actions: {
                    if unpaired {
                        Button("Pair Again", action: pairAgain)
                    }
                    Button("Retry") { Task { await refresh() } }
                }
            } else if let library, let client {
                if library.videos.isEmpty {
                    ContentUnavailableView {
                        Label("No Videos", systemImage: "film")
                    } description: {
                        Text("This server has no videos in its library.")
                    } actions: {
                        Button("Retry") { Task { await refresh() } }
                    }
                } else {
                    shelves(library, client)
                }
            } else {
                ProgressView("Loading library…")
            }
        }
        .navigationTitle(library?.serverName ?? server.name)
        .task(id: pairingRevision) { await refresh() }
        .onChange(of: scenePhase) {
            if scenePhase == .active { Task { await refresh() } }
        }
    }

    private func shelves(_ library: RemoteLibrary, _ client: RemoteClient) -> some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 72) {
                let films = library.films
                if !films.isEmpty {
                    shelf(String(localized: "Videos"), films, library: library, client: client)
                }
                ForEach(library.shows) { show in
                    shelf(show.name, show.episodes, library: library, client: client)
                }
            }
            .padding(.vertical, 32)
        }
        .scrollClipDisabled()
    }

    private func shelf(_ title: String, _ videos: [RemoteVideo], library: RemoteLibrary, client: RemoteClient) -> some View {
        VStack(alignment: .leading, spacing: 32) {
            Text(title)
                .font(.title3)
                .fontWeight(.semibold)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            LazyVGrid(
                columns: Array(repeating: GridItem(.flexible(), spacing: 48, alignment: .top), count: 4),
                alignment: .leading, spacing: 64
            ) {
                ForEach(videos) { video in
                    VideoCard(video: video, client: client, progress: store.progress(for: video, on: server)?.fraction) {
                        start(video, library: library, client: client)
                    }
                }
            }
        }
        .focusSection()
    }

    private func start(_ video: RemoteVideo, library: RemoteLibrary, client: RemoteClient) {
        let progress = store.progress(for: video, on: server)
        var request = PlaybackRequest(
            title: video.title, source: .remote(client, video, library.playbackQualities),
            resume: progress?.resumePosition ?? 0
        ) { store.record($0, for: video, on: server, client: client) }
        request.externalMetadata = InfoPanel.metadata(for: video, poster: Poster.cached(client, video))
        play(request)
    }

    private func refresh() async {
        do {
            let client = try server.client()
            let library = try await client.library()
            try Task.checkCancellation()
            self.client = client
            self.library = library
            error = nil
            unpaired = false
        } catch is CancellationError {
            return
        } catch RemoteError.unpaired {
            unpaired = true
            error = RemoteError.unpaired.localizedDescription
        } catch {
            unpaired = false
            self.error = error.localizedDescription
        }
    }
}

private struct VideoCard: View {
    let video: RemoteVideo
    let client: RemoteClient
    let progress: Double?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 0) {
                Poster(client: client, video: video)
                    .aspectRatio(16 / 9, contentMode: .fit)
                    .overlay(alignment: .bottom) {
                        if let progress {
                            ProgressView(value: progress)
                                .padding(.horizontal, 20)
                                .padding(.bottom, 14)
                                .accessibilityLabel("Playback progress")
                        }
                    }
                VStack(alignment: .leading, spacing: 6) {
                    Text(video.title)
                        .font(.callout)
                        .fontWeight(.medium)
                        .lineLimit(2, reservesSpace: true)
                    // A blank line keeps every card in a row the same height.
                    Text(video.detail ?? " ")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .buttonStyle(.card)
        .disabled(!video.complete)
        .accessibilityIdentifier("remote-video")
    }
}

/// A server poster, decoded at card size and kept in memory.
private struct Poster: View {
    let client: RemoteClient
    let video: RemoteVideo
    @State private var image: UIImage?
    private static let cache: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.countLimit = 300
        return cache
    }()

    var body: some View {
        Color.secondary.opacity(0.12)
            .overlay {
                if let image {
                    Image(uiImage: image).resizable().scaledToFill()
                } else {
                    Image(systemName: "film")
                        .font(.system(size: 56))
                        .foregroundStyle(.secondary)
                }
            }
            .clipped()
            .accessibilityHidden(true)
            .task(id: Self.key(client, video)) {
                let key = Self.key(client, video) as NSString
                if let cached = Self.cache.object(forKey: key) {
                    image = cached
                    return
                }
                image = nil
                guard video.poster, let data = try? await client.poster(id: video.id),
                      let decoded = UIImage(data: data) else { return }
                let poster = await decoded.byPreparingThumbnail(ofSize: Self.decodedSize(decoded.size)) ?? decoded
                guard !Task.isCancelled else { return }
                Self.cache.setObject(poster, forKey: key)
                image = poster
            }
    }

    static func cached(_ client: RemoteClient, _ video: RemoteVideo) -> UIImage? {
        cache.object(forKey: key(client, video) as NSString)
    }

    private static func key(_ client: RemoteClient, _ video: RemoteVideo) -> String {
        "\(client.address.label)/\(video.id)/\(video.poster)"
    }

    /// A four-column card is under 480 points wide, or 960 pixels on a 4K TV.
    private static func decodedSize(_ size: CGSize) -> CGSize {
        let scale = min(1, 960 / max(size.width, 1))
        return CGSize(width: (size.width * scale).rounded(), height: (size.height * scale).rounded())
    }
}

/// Title, show and poster for the player's info panel and transport bar.
private enum InfoPanel {
    static func metadata(for video: RemoteVideo, poster: UIImage?) -> [AVMetadataItem] {
        var items = [item(.commonIdentifierTitle, video.title as NSString)]
        if let episode = video.episode {
            let subtitle = [episode.show, video.detail].compactMap { $0 }.joined(separator: " · ")
            items.append(item(.iTunesMetadataTrackSubTitle, subtitle as NSString))
        }
        if let data = poster?.jpegData(compressionQuality: 0.85) {
            let artwork = item(.commonIdentifierArtwork, data as NSData)
            artwork.dataType = kCMMetadataBaseDataType_JPEG as String
            items.append(artwork)
        }
        return items
    }

    private static func item(_ identifier: AVMetadataIdentifier, _ value: NSCopying & NSObjectProtocol) -> AVMutableMetadataItem {
        let item = AVMutableMetadataItem()
        item.identifier = identifier
        item.value = value
        item.extendedLanguageTag = "und"
        return item
    }
}
