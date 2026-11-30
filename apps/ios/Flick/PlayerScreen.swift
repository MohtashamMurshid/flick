import AVKit
import SwiftUI

struct PlayerScreen: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @State private var session: PlaybackSession

    init(request: PlaybackRequest) {
        _session = State(initialValue: PlaybackSession(request: request))
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(session.request.title)
                    .font(.headline)
                    .lineLimit(1)
                    .accessibilityIdentifier("playing-title")
                Spacer()
                if !session.subtitleTracks.isEmpty {
                    Menu {
                        Button {
                            session.selectSubtitle(nil)
                        } label: {
                            option(String(localized: "Off"), selected: session.selectedSubtitle == nil)
                        }
                        ForEach(session.subtitleTracks) { track in
                            Button {
                                session.selectSubtitle(track)
                            } label: {
                                option(track.name, selected: session.selectedSubtitle == track)
                            }
                        }
                    } label: {
                        Label("Server subtitles", systemImage: "captions.bubble")
                            .labelStyle(.iconOnly)
                    }
                    .accessibilityIdentifier("server-subtitles")
                }
                if session.request.isRemote {
                    Menu {
                        ForEach(session.request.qualities) { quality in
                            Button {
                                session.quality = quality
                            } label: {
                                option(quality.label, selected: session.quality == quality)
                            }
                        }
                        if session.request.qualities.count == 1 {
                            Text("This server offers Original quality only.")
                        }
                    } label: {
                        Label(session.quality.label, systemImage: "slider.horizontal.3")
                    }
                    .menuStyle(.borderlessButton)
                    .accessibilityLabel("Quality")
                    .accessibilityValue(session.quality.label)
                    .accessibilityIdentifier("quality")
                }
                Button("Done") { dismiss() }
                    .padding(.leading, 4)
                    .accessibilityIdentifier("close-player")
            }
            .padding()
            NativePlayer(player: session.player, caption: session.caption)
                .overlay {
                    if let error = session.error {
                        ContentUnavailableView {
                            Label("Playback failed", systemImage: "exclamationmark.circle")
                        } description: {
                            Text(error)
                        }
                        .background(.black)
                        .accessibilityIdentifier("playback-error")
                    } else if session.loading {
                        ProgressView("Opening video…")
                            .accessibilityIdentifier("opening-video")
                            .padding()
                            .background(.black.opacity(0.8), in: .rect(cornerRadius: 12))
                            .allowsHitTesting(false)
                    }
                }
        }
        .foregroundStyle(.white)
        .background(.black)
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

    private func option(_ label: String, selected: Bool) -> some View {
        Label {
            Text(label)
        } icon: {
            if selected { Image(systemName: "checkmark") }
        }
    }
}

private struct NativePlayer: UIViewControllerRepresentable {
    let player: AVPlayer
    let caption: String?

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.player = player
        controller.allowsPictureInPicturePlayback = true
        controller.canStartPictureInPictureAutomaticallyFromInline = true
        controller.delegate = context.coordinator
        if let overlay = controller.contentOverlayView {
            let label = context.coordinator.label
            label.translatesAutoresizingMaskIntoConstraints = false
            overlay.addSubview(label)
            let bottom = label.bottomAnchor.constraint(equalTo: overlay.bottomAnchor, constant: -12)
            NSLayoutConstraint.activate([
                label.centerXAnchor.constraint(equalTo: overlay.centerXAnchor),
                bottom,
                label.widthAnchor.constraint(lessThanOrEqualTo: overlay.widthAnchor, multiplier: 0.86)
            ])
            context.coordinator.videoBounds = controller.observe(\.videoBounds, options: [.initial, .new]) { [weak overlay] controller, _ in
                DispatchQueue.main.async {
                    guard let overlay else { return }
                    let rect = overlay.convert(controller.videoBounds, from: controller.view)
                    if !rect.isEmpty {
                        bottom.constant = min(0, rect.maxY - overlay.bounds.maxY) - 12
                    }
                }
            }
        }
        return controller
    }

    func updateUIViewController(_ controller: AVPlayerViewController, context: Context) {
        context.coordinator.label.text = caption.map { "  " + $0 + "  " }
        context.coordinator.label.isHidden = caption == nil
    }

    final class Coordinator: NSObject, AVPlayerViewControllerDelegate {
        var videoBounds: NSKeyValueObservation?
        let label: UILabel = {
            let label = UILabel()
            label.numberOfLines = 0
            label.textAlignment = .center
            label.font = .preferredFont(forTextStyle: .headline)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = .white
            label.backgroundColor = UIColor.black.withAlphaComponent(0.8)
            label.layer.cornerRadius = 4
            label.clipsToBounds = true
            label.isHidden = true
            return label
        }()

        func playerViewControllerShouldAutomaticallyDismissAtPictureInPictureStart(
            _ playerViewController: AVPlayerViewController
        ) -> Bool { false }

        func playerViewController(
            _ playerViewController: AVPlayerViewController,
            restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completionHandler: @escaping (Bool) -> Void
        ) {
            completionHandler(playerViewController.viewIfLoaded?.window != nil)
        }
    }
}
