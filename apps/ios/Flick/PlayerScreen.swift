import AVKit
import SwiftUI

struct PlayerScreen: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @State private var session: PlaybackSession
    @State private var gestures: PlayerGestureModel
    @State private var opening = OpeningDelay()
    @State private var showOpening = false
    @State private var openedQuality: RemoteQuality?

    init(request: PlaybackRequest) {
        let session = PlaybackSession(request: request)
        _session = State(initialValue: session)
        _gestures = State(initialValue: PlayerGestureModel(session: session))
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
            NativePlayer(player: session.player, caption: session.caption, gestures: gestures)
                // VoiceOver reaches the side seeks through the video's
                // actions. SwiftUI lists the outer action first.
                .accessibilityAction(named: Text("Skip Forward 10 Seconds")) {
                    gestures.seek(.forward, at: nil)
                }
                .accessibilityAction(named: Text("Skip Back 10 Seconds")) {
                    gestures.seek(.backward, at: nil)
                }
                .overlay {
                    if let error = session.error {
                        ContentUnavailableView {
                            Label("Playback failed", systemImage: "exclamationmark.circle")
                        } description: {
                            Text(error)
                        }
                        .background(.black)
                        .accessibilityIdentifier("playback-error")
                    } else if showOpening {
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
        .task(id: session.quality) { await openIfNeeded() }
        .task(id: session.loading) { await followLoading() }
        .onChange(of: scenePhase) {
            if scenePhase != .active { session.checkpoint(force: true) }
        }
        .alert("Subtitles unavailable", isPresented: Binding(
            get: { session.subtitleError != nil },
            set: { if !$0 { session.subtitleError = nil } }
        )) {
            Button("OK") { session.subtitleError = nil }
        } message: {
            Text(session.subtitleError ?? "")
        }
    }

    /// Opens the video at the chosen quality. AVKit's full screen covers this
    /// screen, and SwiftUI starts its tasks again when it shows once more, so
    /// a quality that's already open isn't opened again.
    private func openIfNeeded() async {
        let quality = session.quality
        guard openedQuality != quality else { return }
        await session.open()
        if !Task.isCancelled { openedQuality = quality }
    }

    /// Shows "Opening video…" only once opening has taken a while, and keeps
    /// it up long enough to read.
    private func followLoading() async {
        let busy = session.loading
        while !Task.isCancelled {
            showOpening = opening.update(busy: busy, now: .now)
            guard let next = opening.nextChange else { return }
            try? await Task.sleep(until: next, clock: .continuous)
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

/// "Opening video…" waits until opening has lasted `showAfter`, so a video
/// that opens at once never flashes it. Once shown, it stays at least
/// `minimumShown`, so it doesn't flicker. These match the desktop player's
/// `OPEN_DELAY` and `LOADING_MIN`.
struct OpeningDelay: Equatable {
    static let showAfter: Duration = .milliseconds(300)
    static let minimumShown: Duration = .milliseconds(400)

    private var started: ContinuousClock.Instant?
    private var shown: ContinuousClock.Instant?

    /// Feeds the current state and returns whether to show the indicator.
    mutating func update(busy: Bool, now: ContinuousClock.Instant) -> Bool {
        if busy {
            let started = self.started ?? now
            self.started = started
            if shown == nil, now - started >= Self.showAfter { shown = now }
        } else {
            started = nil
            if let shown, now - shown >= Self.minimumShown { self.shown = nil }
        }
        return shown != nil
    }

    /// When the answer next changes by time alone: the end of the delay while
    /// opening runs unseen, or the end of the minimum once it's over but
    /// still shown.
    var nextChange: ContinuousClock.Instant? {
        if let started, shown == nil { return started + Self.showAfter }
        if let shown, started == nil { return shown + Self.minimumShown }
        return nil
    }
}

private struct NativePlayer: UIViewControllerRepresentable {
    let player: AVPlayer
    let caption: String?
    let gestures: PlayerGestureModel

    func makeCoordinator() -> Coordinator { Coordinator(gestures: gestures) }

    /// The session ends only when the player leaves the screen for good, as
    /// when Done dismisses it. AVKit's full screen only covers the screen, so
    /// `onDisappear` would close the session under it and leave it black.
    static func dismantleUIViewController(_ controller: AVPlayerViewController, coordinator: Coordinator) {
        coordinator.gestures.endHold()
        coordinator.gestures.endRun()
        coordinator.gestures.session.close()
    }

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.player = player
        controller.allowsPictureInPicturePlayback = true
        controller.canStartPictureInPictureAutomaticallyFromInline = true
        controller.delegate = context.coordinator
        if let overlay = controller.contentOverlayView {
            let gestureOverlay = PlayerGestureOverlayView(model: gestures)
            gestureOverlay.frame = overlay.bounds
            gestureOverlay.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            overlay.insertSubview(gestureOverlay, at: 0)
            let recognizers = context.coordinator.recognizers
            gestureOverlay.movedToWindow = { [weak controller] view in
                guard let controller else { return }
                recognizers.attach(to: controller, overlay: view)
            }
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
                    // videoBounds is in the coordinates of the view that holds the
                    // video, which AVKit moves into its full screen presentation
                    // along with the overlay, away from the controller's view.
                    let rect = overlay.convert(controller.videoBounds, from: overlay.superview ?? controller.view)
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
        let gestures: PlayerGestureModel
        let recognizers: PlayerGestureRecognizers
        var videoBounds: NSKeyValueObservation?

        @MainActor init(gestures: PlayerGestureModel) {
            self.gestures = gestures
            recognizers = PlayerGestureRecognizers(model: gestures)
        }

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

        /// AVKit pauses as its full screen closes, whether by Close or a swipe.
        /// Leaving full screen should hand playback back as it was, so a video
        /// that was playing goes on at the same rate.
        func playerViewController(
            _ playerViewController: AVPlayerViewController,
            willEndFullScreenPresentationWithAnimationCoordinator coordinator: any UIViewControllerTransitionCoordinator
        ) {
            guard let player = playerViewController.player, player.rate > 0 else { return }
            let rate = player.rate
            coordinator.animate(alongsideTransition: nil) { _ in
                guard player.rate == 0, let item = player.currentItem else { return }
                let atEnd = item.duration.isNumeric && item.currentTime() >= item.duration
                if !atEnd { player.rate = rate }
            }
        }

        func playerViewControllerWillStartPictureInPicture(_ playerViewController: AVPlayerViewController) {
            MainActor.assumeIsolated { gestures.setPictureInPicture(true) }
        }

        func playerViewControllerDidStopPictureInPicture(_ playerViewController: AVPlayerViewController) {
            MainActor.assumeIsolated { gestures.setPictureInPicture(false) }
        }

        func playerViewController(
            _ playerViewController: AVPlayerViewController,
            failedToStartPictureInPictureWithError error: any Error
        ) {
            MainActor.assumeIsolated { gestures.setPictureInPicture(false) }
        }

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
