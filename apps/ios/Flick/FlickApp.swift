import AVFoundation
import SwiftUI

@main
struct FlickApp: App {
    var body: some Scene {
        WindowGroup {
            FlickHome()
        }
    }
}

private struct FlickHome: View {
    @Environment(\.scenePhase) private var scenePhase
    @State private var store = LibraryStore()
    @State private var playback: PlaybackRequest?
    @State private var selectedTab: Tab = .local
    @State private var showingImporter = false
    @State private var importCount = 0
    @State private var fileError: String?

    enum Tab { case local, remote }

    var body: some View {
        TabView(selection: $selectedTab) {
            NavigationStack {
                localLibrary
                    .navigationTitle("On This Device")
                    .toolbar {
                        ToolbarItem(placement: .primaryAction) {
                            Button {
                                showingImporter = true
                            } label: {
                                Label("Import Videos", systemImage: "plus")
                            }
                            .accessibilityIdentifier("import-videos")
                        }
                    }
            }
            .tabItem { Label("On This Device", systemImage: "film") }
            .tag(Tab.local)

            RemoteServersView(store: store) { playback = $0 }
                .tabItem { Label("Remote Libraries", systemImage: "server.rack") }
                .tag(Tab.remote)
        }
        .fileImporter(isPresented: $showingImporter, allowedContentTypes: LocalVideo.importTypes, allowsMultipleSelection: true) {
            switch $0 {
            case .success(let urls): importVideos(urls)
            case .failure(let error): fileError = error.localizedDescription
            }
        }
        .onOpenURL { importVideos([$0]) }
        .onChange(of: scenePhase) {
            if scenePhase == .active { store.reloadLocal() }
        }
        .fullScreenCover(item: $playback) { PlayerScreen(request: $0) }
        .alert("Video library", isPresented: Binding(
            get: { fileError != nil },
            set: { if !$0 { fileError = nil } }
        )) {
            Button("OK") { fileError = nil }
        } message: {
            Text(fileError ?? "")
        }
    }

    @ViewBuilder private var localLibrary: some View {
        if store.localVideos.isEmpty {
            if importCount > 0 {
                ProgressView("Importing videos…")
            } else {
                ContentUnavailableView {
                    Label("No Videos", systemImage: "film")
                } description: {
                    Text("Import videos from Files to watch them here.")
                } actions: {
                    Button("Import Videos") { showingImporter = true }
                        .buttonStyle(.borderedProminent)
                }
            }
        } else {
            List {
                if importCount > 0 { ProgressView("Importing videos…") }
                ForEach(store.localVideos) { video in
                    let progress = store.progress(for: video)
                    Button {
                        playback = PlaybackRequest(
                            title: video.title, source: .local(video.url), resume: progress?.resumePosition ?? 0
                        ) { store.record($0, for: video) }
                    } label: {
                        VideoRow(title: video.title, detail: nil, progress: progress?.fraction) {
                            VideoThumbnail.local(video.url)
                        }
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("local-video")
                    .swipeActions {
                        Button("Delete", systemImage: "trash", role: .destructive) {
                            do { try store.delete(video) }
                            catch { fileError = error.localizedDescription }
                        }
                    }
                }
            }
            .listStyle(.plain)
            .refreshable { store.reloadLocal() }
        }
    }

    private func importVideos(_ urls: [URL]) {
        selectedTab = .local
        importCount += 1
        Task {
            defer { importCount -= 1 }
            do { try await store.importVideos(urls) }
            catch { fileError = error.localizedDescription }
        }
    }
}

struct RemoteServersView: View {
    let store: LibraryStore
    let play: (PlaybackRequest) -> Void
    @State private var selectedServer: PairedServer?
    @State private var pairingRevision = 0
    @State private var pairRequest: PairRequest?
    @State private var forgetRequest: PairedServer?
    @State private var error: String?

    private struct PairRequest: Identifiable {
        var id = UUID()
        var server: PairedServer?
    }

    var body: some View {
        NavigationStack {
            Group {
                if store.servers.isEmpty {
                    ContentUnavailableView {
                        Label("No Remote Libraries", systemImage: "server.rack")
                    } description: {
                        Text("Pair with a Flick server to watch its videos.")
                    } actions: {
                        Button("Add Server") { pairRequest = PairRequest() }
                            .buttonStyle(.borderedProminent)
                    }
                } else {
                    List(store.servers) { server in
                        Button {
                            selectedServer = server
                        } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(server.name).font(.headline)
                                Text(server.address.label).font(.subheadline).foregroundStyle(.secondary)
                            }
                        }
                        .buttonStyle(.plain)
                        .swipeActions {
                            Button("Forget", systemImage: "trash", role: .destructive) { forgetRequest = server }
                        }
                    }
                }
            }
            .navigationTitle("Remote Libraries")
            .navigationDestination(item: $selectedServer) { server in
                RemoteLibraryView(server: server, store: store, play: play, pairingRevision: pairingRevision) {
                    pairRequest = PairRequest(server: server)
                }
                .id(server.id)
            }
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    Button {
                        pairRequest = PairRequest()
                    } label: {
                        Label("Add Server", systemImage: "plus")
                    }
                    .accessibilityIdentifier("add-server")
                }
            }
            .sheet(item: $pairRequest) { request in
                PairServerView(store: store, server: request.server) { server in
                    selectedServer = server
                    pairingRevision += 1
                }
            }
            .confirmationDialog("Forget this server?", isPresented: Binding(
                get: { forgetRequest != nil },
                set: { if !$0 { forgetRequest = nil } }
            ), titleVisibility: .visible, presenting: forgetRequest) { server in
                Button("Forget", role: .destructive) {
                    do { try store.forget(server) }
                    catch { self.error = error.localizedDescription }
                }
            }
            .alert("Remote Libraries", isPresented: Binding(
                get: { error != nil },
                set: { if !$0 { error = nil } }
            )) {
                Button("OK") { error = nil }
            } message: {
                Text(error ?? "")
            }
        }
    }
}

private struct PairServerView: View {
    @Environment(\.dismiss) private var dismiss
    let store: LibraryStore
    let server: PairedServer?
    let paired: (PairedServer) -> Void
    @State private var address = ""
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @FocusState private var focus: Field?

    enum Field { case address, code }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Server address", text: $address, prompt: Text("flick.local:47117"))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .keyboardType(.URL)
                        .textContentType(.URL)
                        .submitLabel(.next)
                        .onSubmit { focus = .code }
                        .focused($focus, equals: .address)
                        .accessibilityIdentifier("server-address")
                    TextField("Pairing code", text: $code, prompt: Text("6-digit code"))
                        .textContentType(.oneTimeCode)
                        .keyboardType(.numberPad)
                        .focused($focus, equals: .code)
                        .accessibilityIdentifier("pairing-code")
                } footer: {
                    Text("Open a pairing code on the Flick server, then enter its address and the code shown there.")
                }
                if let error {
                    Text(error).foregroundStyle(.red)
                        .accessibilityIdentifier("pairing-error")
                }
                if busy { ProgressView("Pairing…") }
            }
            .navigationTitle(server == nil ? String(localized: "Add Server") : String(localized: "Pair Again"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }.disabled(busy)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Pair", action: pair)
                        .disabled(busy || address.isEmpty || code.count != 6)
                        .accessibilityIdentifier("pair-server")
                }
            }
        }
        .onAppear { address = server?.address.label ?? "" }
        .interactiveDismissDisabled(busy)
    }

    private func pair() {
        focus = nil
        error = nil
        busy = true
        Task {
            defer { busy = false }
            do {
                let server = try await store.pair(address: address, code: code)
                dismiss()
                paired(server)
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}

private struct RemoteLibraryView: View {
    @Environment(\.scenePhase) private var scenePhase
    let server: PairedServer
    let store: LibraryStore
    let play: (PlaybackRequest) -> Void
    let pairingRevision: Int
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
                        Button("Pair Again", action: pairAgain).buttonStyle(.borderedProminent)
                    }
                    Button("Retry") { Task { await refresh() } }.buttonStyle(.bordered)
                }
            } else if let library, let client {
                if library.videos.isEmpty {
                    ContentUnavailableView("No Videos", systemImage: "film", description: Text("This server has no videos in its library."))
                        .refreshable { await refresh() }
                } else {
                    videoList(library, client)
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

    private func videoList(_ library: RemoteLibrary, _ client: RemoteClient) -> some View {
        let videos = library.videos.filter { $0.episode == nil }
        let shows = Dictionary(grouping: library.videos.filter { $0.episode != nil }) { $0.episode?.show ?? "" }
        return List {
            if !videos.isEmpty {
                Section("Videos") {
                    rows(videos, library: library, client: client)
                }
            }
            ForEach(shows.keys.sorted { $0.localizedStandardCompare($1) == .orderedAscending }, id: \.self) { show in
                Section(show) {
                    let episodes = (shows[show] ?? []).sorted {
                        ($0.episode?.season ?? 0, $0.episode?.number ?? 0) < ($1.episode?.season ?? 0, $1.episode?.number ?? 0)
                    }
                    rows(episodes, library: library, client: client)
                }
            }
        }
        .listStyle(.plain)
        .refreshable { await refresh() }
    }

    private func rows(_ videos: [RemoteVideo], library: RemoteLibrary, client: RemoteClient) -> some View {
        ForEach(videos) { video in
            let progress = store.progress(for: video, on: server)
            Button {
                play(PlaybackRequest(
                    title: video.title, source: .remote(client, video, library.playbackQualities),
                    resume: progress?.resumePosition ?? 0
                ) { store.record($0, for: video, on: server, client: client) })
            } label: {
                VideoRow(title: video.title, detail: detail(for: video), progress: progress?.fraction) {
                    VideoThumbnail.remote(client, video: video)
                }
            }
            .buttonStyle(.plain)
            .disabled(!video.complete)
            .accessibilityIdentifier("remote-video")
        }
    }

    private func detail(for video: RemoteVideo) -> String? {
        if !video.complete { return String(localized: "Waiting for server download") }
        if let episode = video.episode {
            return String(localized: "Season \(episode.season), Episode \(episode.number)")
        }
        if video.duration > 0 {
            return Duration.seconds(video.duration).formatted(.time(pattern: .hourMinuteSecond))
        }
        return nil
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

private struct VideoRow<Thumbnail: View>: View {
    let title: String
    let detail: String?
    let progress: Double?
    @ViewBuilder var thumbnail: Thumbnail

    var body: some View {
        HStack(spacing: 12) {
            thumbnail
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.headline)
                if let detail {
                    Text(detail).font(.subheadline).foregroundStyle(.secondary)
                }
                if let progress {
                    ProgressView(value: progress)
                        .accessibilityLabel("Playback progress")
                }
            }
            Spacer(minLength: 4)
            Image(systemName: "play.circle")
                .font(.title2)
                .foregroundStyle(.tint)
                .accessibilityHidden(true)
        }
        .contentShape(Rectangle())
        .padding(.vertical, 3)
        .accessibilityElement(children: .combine)
    }
}

private struct VideoThumbnail: View {
    let key: String
    let load: () async -> UIImage?
    @State private var image: UIImage?
    private static let cache = NSCache<NSString, UIImage>()

    var body: some View {
        Color.secondary.opacity(0.12)
            .overlay {
                if let image {
                    Image(uiImage: image).resizable().scaledToFill()
                } else {
                    Image(systemName: "film").foregroundStyle(.secondary)
                }
            }
            .frame(width: 96, height: 54)
            .clipShape(.rect(cornerRadius: 6))
            .accessibilityHidden(true)
            .task(id: key) {
                let cacheKey = key as NSString
                if let thumbnail = Self.cache.object(forKey: cacheKey) {
                    image = thumbnail
                    return
                }
                image = nil
                guard let thumbnail = await load(), !Task.isCancelled else { return }
                Self.cache.setObject(thumbnail, forKey: cacheKey)
                image = thumbnail
            }
    }

    static func local(_ url: URL) -> Self {
        let modification = (try? url.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
        return Self(key: "\(url.path)/\(modification?.timeIntervalSince1970 ?? 0)") {
            let asset = AVURLAsset(url: url)
            let generator = AVAssetImageGenerator(asset: asset)
            generator.appliesPreferredTrackTransform = true
            generator.maximumSize = CGSize(width: 320, height: 180)
            let time = CMTime(seconds: 0.2, preferredTimescale: 600)
            guard let result = try? await generator.image(at: time) else { return nil }
            return UIImage(cgImage: result.image)
        }
    }

    static func remote(_ client: RemoteClient, video: RemoteVideo) -> Self {
        Self(key: "\(client.address.label)/\(video.id)/\(video.poster)") {
            guard video.poster, let data = try? await client.poster(id: video.id) else { return nil }
            return UIImage(data: data)
        }
    }
}
