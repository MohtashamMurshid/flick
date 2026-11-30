import AVKit
import SwiftUI

/// Full-screen playback with the system transport bar and info panel. Quality
/// and server subtitles are custom transport bar menus.
struct TVPlayerView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @State private var session: PlaybackSession

    init(request: PlaybackRequest) {
        _session = State(initialValue: PlaybackSession(request: request))
    }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let error = session.error {
                failure(error)
            } else {
                TVNativePlayer(
                    player: session.player,
                    caption: session.caption,
                    menus: TVPlayerMenus(
                        qualities: session.request.qualities, quality: session.quality,
                        subtitles: session.subtitleTracks, subtitle: session.selectedSubtitle
                    ),
                    selectQuality: { session.quality = $0 },
                    selectSubtitle: { session.selectSubtitle($0) },
                    close: { dismiss() }
                )
                .ignoresSafeArea()
                if session.loading {
                    ProgressView("Opening video…")
                        .padding(40)
                        .background(.black.opacity(0.8), in: .rect(cornerRadius: 24))
                        .allowsHitTesting(false)
                        .accessibilityIdentifier("opening-video")
                }
            }
        }
        .preferredColorScheme(.dark)
        .task(id: session.quality) { await session.open() }
        .onChange(of: scenePhase) {
            if scenePhase != .active { session.checkpoint(force: true) }
        }
        .onDisappear { session.close() }
        .alert("Subtitles unavailable", isPresented: Binding(
            get: { session.subtitleError != nil },
            set: { if !$0 { session.subtitleError = nil } }
        )) {
            Button("OK") { session.subtitleError = nil }
        } message: {
            Text(session.subtitleError ?? "")
        }
    }

    private func failure(_ message: String) -> some View {
        ContentUnavailableView {
            Label("Playback failed", systemImage: "exclamationmark.circle")
        } description: {
            Text(message)
        } actions: {
            ForEach(session.request.qualities.filter { $0 != session.quality }) { quality in
                Button(String(localized: "Play at \(quality.label)")) { session.quality = quality }
            }
            Button("Close") { dismiss() }
        }
        .accessibilityIdentifier("playback-error")
    }
}

struct TVPlayerMenus: Equatable {
    var qualities: [RemoteQuality]
    var quality: RemoteQuality
    var subtitles: [SubtitleTrack]
    var subtitle: SubtitleTrack?
}

private struct TVNativePlayer: UIViewControllerRepresentable {
    let player: AVPlayer
    let caption: String?
    let menus: TVPlayerMenus
    let selectQuality: @MainActor (RemoteQuality) -> Void
    let selectSubtitle: @MainActor (SubtitleTrack?) -> Void
    let close: @MainActor () -> Void

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.player = player
        // Closing the player stops its relay, which Picture in Picture would outlive.
        controller.allowsPictureInPicturePlayback = false
        controller.delegate = context.coordinator
        if let overlay = controller.contentOverlayView {
            // tvOS does not report the picture's bounds, so captions sit at the
            // bottom of the title-safe area, as TV captions usually do.
            let label = context.coordinator.label
            label.translatesAutoresizingMaskIntoConstraints = false
            overlay.addSubview(label)
            NSLayoutConstraint.activate([
                label.centerXAnchor.constraint(equalTo: overlay.centerXAnchor),
                label.bottomAnchor.constraint(equalTo: overlay.bottomAnchor, constant: -60),
                label.widthAnchor.constraint(lessThanOrEqualTo: overlay.widthAnchor, multiplier: 0.8)
            ])
        }
        return controller
    }

    func updateUIViewController(_ controller: AVPlayerViewController, context: Context) {
        let coordinator = context.coordinator
        coordinator.close = close
        coordinator.label.text = caption.map { "  " + $0 + "  " }
        coordinator.label.isHidden = caption == nil
        if coordinator.menus != menus {
            coordinator.menus = menus
            controller.transportBarCustomMenuItems = transportBarMenus()
        }
    }

    static func dismantleUIViewController(_ controller: AVPlayerViewController, coordinator: Coordinator) {
        controller.player = nil
    }

    private func transportBarMenus() -> [UIMenuElement] {
        var items: [UIMenuElement] = []
        if !menus.subtitles.isEmpty {
            let off = UIAction(title: String(localized: "Off"), state: menus.subtitle == nil ? .on : .off) { _ in
                selectSubtitle(nil)
            }
            let tracks = menus.subtitles.map { track in
                UIAction(title: track.name, state: menus.subtitle == track ? .on : .off) { _ in selectSubtitle(track) }
            }
            items.append(UIMenu(
                title: String(localized: "Server subtitles"), image: UIImage(systemName: "captions.bubble"),
                options: .singleSelection, children: [off] + tracks
            ))
        }
        var qualities: [UIMenuElement] = menus.qualities.map { quality in
            UIAction(title: quality.label, state: menus.quality == quality ? .on : .off) { _ in selectQuality(quality) }
        }
        if menus.qualities.count == 1 {
            qualities.append(UIAction(
                title: String(localized: "This server offers Original quality only."), attributes: .disabled
            ) { _ in })
        }
        items.append(UIMenu(
            title: String(localized: "Quality"), image: UIImage(systemName: "slider.horizontal.3"),
            options: .singleSelection, children: qualities
        ))
        return items
    }

    // AVKit calls its delegate on the main thread.
    @MainActor final class Coordinator: NSObject, @preconcurrency AVPlayerViewControllerDelegate {
        var close: @MainActor () -> Void = {}
        var menus: TVPlayerMenus?
        let label: UILabel = {
            let label = UILabel()
            label.numberOfLines = 0
            label.textAlignment = .center
            label.font = .preferredFont(forTextStyle: .title3)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = .white
            label.backgroundColor = UIColor.black.withAlphaComponent(0.8)
            label.layer.cornerRadius = 8
            label.clipsToBounds = true
            label.isHidden = true
            return label
        }()

        /// Menu with the transport bar hidden. Embedded in SwiftUI, the
        /// controller cannot dismiss itself, so close the full-screen cover.
        func playerViewControllerShouldDismiss(_ playerViewController: AVPlayerViewController) -> Bool {
            close()
            return false
        }
    }
}
