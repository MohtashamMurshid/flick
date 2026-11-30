import SwiftUI

@main
struct FlickTVApp: App {
    var body: some Scene {
        WindowGroup {
            TVHome()
        }
    }
}

/// Screens pushed on the home navigation stack.
enum TVRoute: Hashable {
    case pair(PairedServer?)
    case library(PairedServer)
}

private struct TVHome: View {
    @State private var store = LibraryStore()
    @State private var path: [TVRoute] = []
    @State private var playback: PlaybackRequest?
    @State private var pairingRevision = 0
    @State private var forgetRequest: PairedServer?
    @State private var error: String?

    var body: some View {
        NavigationStack(path: $path) {
            servers
                .navigationTitle("Remote Libraries")
                .navigationDestination(for: TVRoute.self) { route in
                    switch route {
                    case .pair(let server):
                        TVPairServerView(store: store, server: server) { paired in
                            pairingRevision += 1
                            path = [.library(paired)]
                        }
                    case .library(let server):
                        TVLibraryView(server: server, store: store, pairingRevision: pairingRevision) {
                            playback = $0
                        } pairAgain: {
                            path.append(.pair(server))
                        }
                        .id(server.id)
                    }
                }
        }
        .fullScreenCover(item: $playback) { TVPlayerView(request: $0) }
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

    @ViewBuilder private var servers: some View {
        if store.servers.isEmpty {
            ContentUnavailableView {
                Label("No Remote Libraries", systemImage: "server.rack")
            } description: {
                Text("Pair with a Flick server to watch its videos.")
            } actions: {
                NavigationLink("Add Server", value: TVRoute.pair(nil))
                    .accessibilityIdentifier("add-server")
            }
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 420), spacing: 48)], spacing: 48) {
                    ForEach(store.servers) { server in
                        NavigationLink(value: TVRoute.library(server)) {
                            ServerCard(title: server.name, detail: server.address.label, systemImage: "server.rack")
                        }
                        .buttonStyle(.card)
                        .contextMenu {
                            Button("Pair Again", systemImage: "key") { path.append(.pair(server)) }
                            Button("Forget", systemImage: "trash", role: .destructive) { forgetRequest = server }
                        }
                        .accessibilityIdentifier("remote-server")
                    }
                    NavigationLink(value: TVRoute.pair(nil)) {
                        ServerCard(title: String(localized: "Add Server"), detail: nil, systemImage: "plus")
                    }
                    .buttonStyle(.card)
                    .accessibilityIdentifier("add-server")
                }
                .padding(.vertical, 24)
            }
            .scrollClipDisabled()
        }
    }
}

private struct ServerCard: View {
    let title: String
    let detail: String?
    let systemImage: String

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: systemImage)
                .font(.system(size: 64))
                .foregroundStyle(.tint)
                .frame(height: 80)
                .accessibilityHidden(true)
            Text(title)
                .font(.headline)
                .lineLimit(1)
            if let detail {
                Text(detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .padding(32)
        .frame(maxWidth: .infinity, minHeight: 280)
    }
}
