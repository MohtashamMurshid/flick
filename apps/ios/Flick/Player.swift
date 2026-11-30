import AVKit
import SwiftUI

struct PlaybackRequest: Identifiable {
    enum Source {
        case local(URL)
        case remote(RemoteClient, RemoteVideo, [RemoteQuality])
    }

    let id = UUID()
    let title: String
    let source: Source
    let resume: Double
    let save: (PlaybackProgress) -> Void

    var qualities: [RemoteQuality] {
        if case .remote(_, _, let qualities) = source { return qualities }
        return []
    }

    var isRemote: Bool { !qualities.isEmpty }
}

@MainActor @Observable
final class PlaybackSession {
    let player = AVPlayer()
    let request: PlaybackRequest
    var quality: RemoteQuality = .original
    private(set) var loading = true
    private(set) var error: String?
    private(set) var caption: String?
    private(set) var selectedSubtitle: SubtitleTrack?
    var subtitleError: String?

    @ObservationIgnored private var relay: PlaybackRelay?
    @ObservationIgnored private var startupID = UUID()
    @ObservationIgnored private var statusObservation: NSKeyValueObservation?
    @ObservationIgnored private var timeObserver: Any?
    @ObservationIgnored private var endObserver: NSObjectProtocol?
    @ObservationIgnored private var failureObserver: NSObjectProtocol?
    @ObservationIgnored private var subtitleTask: Task<Void, Never>?
    @ObservationIgnored private var cues: SubtitleCues?
    @ObservationIgnored private var preferredPosition: Double
    @ObservationIgnored private var ready = false
    @ObservationIgnored private var ended = false
    @ObservationIgnored private var lastSavedPosition: Double?
    @ObservationIgnored private var lastSavedFinished = false
    @ObservationIgnored private var lastCheckpoint = Date.distantPast
    @ObservationIgnored private var playbackError: RemoteError?

    init(request: PlaybackRequest) {
        self.request = request
        preferredPosition = request.resume
        player.allowsExternalPlayback = !request.isRemote
    }

    var subtitleTracks: [SubtitleTrack] {
        guard case .remote(_, let video, _) = request.source else { return [] }
        let sidecars = video.subtitles.map {
            SubtitleTrack(id: .sidecar($0.index), name: $0.fileName, fileExtension: ($0.fileName as NSString).pathExtension)
        }
        guard quality != .original else { return sidecars }
        return sidecars + (video.embeddedSubtitles ?? []).filter(\.text).map {
            SubtitleTrack(
                id: .embedded($0.track),
                name: $0.title ?? $0.language ?? String(localized: "Track \($0.track + 1)"),
                fileExtension: "vtt"
            )
        }
    }

    func open() async {
        let shouldPlay = !ready || (!ended && player.timeControlStatus != .paused)
        if ready {
            preferredPosition = ended ? 0 : position ?? preferredPosition
            checkpoint(force: true)
        }
        resetPlayer()
        loading = true
        error = nil
        let generation = UUID()
        startupID = generation
        if let selectedSubtitle, !subtitleTracks.contains(selectedSubtitle) { selectSubtitle(nil) }
        do {
            try await PlaybackAudio.activate()
            guard !Task.isCancelled, startupID == generation else { return }
            let url: URL
            switch request.source {
            case .local(let file):
                url = file
            case .remote(let client, let video, _):
                let relay = try PlaybackRelay(client: client, id: video.id, quality: quality) { [weak self] error in
                    Task { @MainActor in
                        guard let self, self.startupID == generation else { return }
                        self.playbackError = error
                        if case .unpaired = error {
                            self.player.pause()
                            self.showPlaybackError()
                        } else if self.error != nil || self.player.currentItem?.status == .failed {
                            self.showPlaybackError()
                        }
                    }
                }
                self.relay = relay
                url = try await relay.start()
            }
            guard !Task.isCancelled, startupID == generation else { return }
            let item = AVPlayerItem(url: url)
            statusObservation = item.observe(\.status, options: [.initial, .new]) { [weak self] item, _ in
                Task { @MainActor in
                    guard let self, self.startupID == generation else { return }
                    switch item.status {
                    case .readyToPlay:
                        if !self.ready {
                            await self.startPlaying(item, generation: generation, shouldPlay: shouldPlay)
                        }
                    case .failed:
                        self.showPlaybackError()
                    default: break
                    }
                }
            }
            endObserver = NotificationCenter.default.addObserver(
                forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.startupID == generation else { return }
                    self.ended = true
                    self.checkpoint(force: true)
                }
            }
            failureObserver = NotificationCenter.default.addObserver(
                forName: .AVPlayerItemFailedToPlayToEndTime, object: item, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.startupID == generation else { return }
                    self.showPlaybackError()
                }
            }
            timeObserver = player.addPeriodicTimeObserver(
                forInterval: CMTime(value: 1, timescale: 4), queue: .main
            ) { [weak self] time in
                MainActor.assumeIsolated {
                    guard let self, self.startupID == generation else { return }
                    if self.ended, let duration = self.duration, time.seconds < duration - 1 {
                        self.ended = false
                    }
                    self.caption = self.cues?.text(at: time.seconds)
                    self.checkpoint()
                }
            }
            player.replaceCurrentItem(with: item)
        } catch {
            guard !Task.isCancelled, startupID == generation else { return }
            self.error = error.localizedDescription
            loading = false
        }
    }

    private func startPlaying(_ item: AVPlayerItem, generation: UUID, shouldPlay: Bool) async {
        var start = preferredPosition
        if let duration, start >= duration - 0.5 { start = 0 }
        if start > 0 {
            await player.seek(to: CMTime(seconds: start, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
        }
        guard startupID == generation, player.currentItem === item else { return }
        ready = true
        loading = false
        if shouldPlay { player.play() }
    }

    func selectSubtitle(_ track: SubtitleTrack?) {
        subtitleTask?.cancel()
        selectedSubtitle = track
        cues = nil
        caption = nil
        subtitleError = nil
        guard let track, case .remote(let client, let video, _) = request.source else { return }
        subtitleTask = Task {
            do {
                let data = try await client.subtitle(id: video.id, track: track)
                try Task.checkCancellation()
                cues = try SubtitleCues(data: data, extension: track.fileExtension)
                caption = cues?.text(at: position ?? 0)
            } catch is CancellationError {
                return
            } catch {
                subtitleError = error.localizedDescription
                selectedSubtitle = nil
            }
        }
    }

    func close() {
        checkpoint(force: true)
        resetPlayer()
        subtitleTask?.cancel()
        PlaybackAudio.deactivate()
    }

    func checkpoint(force: Bool = false) {
        guard ready, let position, force || Date().timeIntervalSince(lastCheckpoint) >= 5,
              ended != lastSavedFinished || abs(position - (lastSavedPosition ?? request.resume)) >= 1 else { return }
        let length = duration ?? 0
        request.save(PlaybackProgress(
            position: position, duration: length, finished: ended,
            updated: UInt64(Date().timeIntervalSince1970)
        ))
        lastCheckpoint = .now
        lastSavedPosition = position
        lastSavedFinished = ended
    }

    private func showPlaybackError() {
        loading = false
        error = playbackError?.localizedDescription ?? unsupportedVideoMessage
    }

    private var unsupportedVideoMessage: String {
        if request.qualities.count > 1 {
            return String(localized: "AVKit could not play this video. Try a different streaming quality.")
        }
        return String(localized: "AVKit could not play this video. The file may be damaged or use an unsupported format.")
    }

    private var position: Double? {
        let value = player.currentTime().seconds
        return value.isFinite && value >= 0 ? value : nil
    }

    private var duration: Double? {
        guard let value = player.currentItem?.duration.seconds, value.isFinite && value > 0 else {
            if case .remote(_, let video, _) = request.source, video.duration > 0 { return video.duration }
            return nil
        }
        return value
    }

    private func resetPlayer() {
        startupID = UUID()
        player.pause()
        statusObservation = nil
        if let timeObserver { player.removeTimeObserver(timeObserver) }
        timeObserver = nil
        if let endObserver { NotificationCenter.default.removeObserver(endObserver) }
        endObserver = nil
        if let failureObserver { NotificationCenter.default.removeObserver(failureObserver) }
        failureObserver = nil
        player.replaceCurrentItem(with: nil)
        relay?.stop()
        relay = nil
        ready = false
        ended = false
        playbackError = nil
        caption = nil
    }
}

private enum PlaybackAudio {
    private static let queue = DispatchQueue(label: "Flick.PlaybackAudio")

    static func activate() async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            queue.async {
                let session = AVAudioSession.sharedInstance()
                do {
                    try session.setCategory(.playback, mode: .moviePlayback)
                    try session.setActive(true)
                    continuation.resume()
                } catch {
                    continuation.resume(throwing: error)
                }
            }
        }
    }

    static func deactivate() {
        queue.async {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }
}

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
