import AVKit
import SwiftUI
import UIKit

/// Which way a side of the video seeks. Left is always backward, also in
/// right-to-left languages, because playback controls aren't mirrored.
enum SeekDirection: Equatable {
    case backward, forward

    var sign: Double { self == .backward ? -1 : 1 }
}

/// YouTube-style seeking from the sides of the video. A double tap on a side
/// starts a run of 10 seconds. While the run lasts, each further tap on the
/// same side adds 10 seconds, and a tap on the other side starts a run in
/// that direction. Targets stay within the video.
struct SeekRun: Equatable {
    static let step: Double = 10
    /// The share of the width on each side that seeks. The middle stays with
    /// the system player.
    static let sideFraction: CGFloat = 0.35
    /// A run ends this long after its last tap. UI tests lengthen it with
    /// FLICK_SEEK_RUN_MS, since XCUITest can take a second between taps.
    static let window: Duration = {
        let override = ProcessInfo.processInfo.environment["FLICK_SEEK_RUN_MS"].flatMap(Int.init)
        if let override, override > 0 { return .milliseconds(override) }
        return .seconds(1)
    }()

    private(set) var direction: SeekDirection?
    private(set) var count = 0
    private(set) var target: Double = 0

    static func direction(atX x: CGFloat, width: CGFloat) -> SeekDirection? {
        guard width > 0 else { return nil }
        if x < width * sideFraction { return .backward }
        if x > width * (1 - sideFraction) { return .forward }
        return nil
    }

    /// Records a tap and returns the position to seek to. A new run starts
    /// from `position`; a run already under way builds on its last target,
    /// which a seek may not have reached yet.
    mutating func tap(_ direction: SeekDirection, position: Double, duration: Double?) -> Double {
        let base = self.direction == nil ? position : target
        count = self.direction == direction ? count + 1 : 1
        self.direction = direction
        var next = max(0, base + direction.sign * Self.step)
        if let duration, duration > 0 { next = min(next, duration) }
        target = next
        return next
    }

    /// The amount the indicator shows: 10 seconds per tap in this run.
    var seconds: Int { count * Int(Self.step) }
}

/// Press-and-hold 2×. Holding plays at 2× without touching `defaultRate`,
/// which the system's speed menu owns. Release puts back the exact rate from
/// before, unless something else, such as a pause, changed the rate meanwhile.
/// A paused video ignores the press, which stays with the system's Live Text
/// and subject lifting on the paused frame.
struct HoldSpeed: Equatable {
    static let rate: Float = 2

    private(set) var restoreRate: Float?

    var isHolding: Bool { restoreRate != nil }

    /// The rate to play at while held, or nil to leave the press alone.
    mutating func begin(currentRate: Float) -> Float? {
        guard restoreRate == nil, currentRate > 0 else { return nil }
        restoreRate = currentRate
        return Self.rate
    }

    /// The rate to restore on release, or nil to leave the player as it is.
    mutating func end(currentRate: Float) -> Float? {
        guard let restoreRate else { return nil }
        self.restoreRate = nil
        return currentRate == Self.rate ? restoreRate : nil
    }
}

/// What the overlay shows for a run of seeks.
struct SeekFeedback: Equatable {
    var direction: SeekDirection
    var seconds: Int
    /// Changes with every tap, to replay the ripple and chevrons.
    var pulse: Int
    /// Where the tap landed, in the overlay's coordinates. Nil for a seek from
    /// an accessibility action.
    var location: CGPoint?
}

/// Seeking and 2× for the iPhone and iPad player, driven by touches on the
/// video and by VoiceOver's custom actions. Nothing here runs in Picture in
/// Picture.
@MainActor @Observable
final class PlayerGestureModel {
    let session: PlaybackSession
    private(set) var feedback: SeekFeedback?
    private(set) var holding = false
    private(set) var pictureInPicture = false
    /// The video's size and whether it fills the player, read at each
    /// gesture, to place the indicator over the picture.
    var videoSize: CGSize = .zero
    var videoFillsPlayer = false

    @ObservationIgnored private var run = SeekRun()
    @ObservationIgnored private var hold = HoldSpeed()
    @ObservationIgnored private var runEnd: Task<Void, Never>?
    @ObservationIgnored private var pulses = 0

    init(session: PlaybackSession) {
        self.session = session
    }

    private var player: AVPlayer { session.player }

    /// True while the video can take seeks and speed changes.
    var isReady: Bool {
        !pictureInPicture && !session.loading && session.error == nil
            && player.currentItem?.status == .readyToPlay
    }

    /// True while a run of seeks is under way and the indicator is up.
    var isSeeking: Bool { feedback != nil }

    var canHold: Bool { isReady && !hold.isHolding && player.rate > 0 }

    func seek(_ direction: SeekDirection, at location: CGPoint?) {
        guard isReady else { return }
        let now = player.currentTime().seconds
        let target = run.tap(direction, position: now.isFinite ? now : 0, duration: session.duration)
        player.seek(
            to: CMTime(seconds: target, preferredTimescale: 600),
            toleranceBefore: .zero, toleranceAfter: .zero
        )
        pulses += 1
        feedback = SeekFeedback(direction: direction, seconds: run.seconds, pulse: pulses, location: location)
        runEnd?.cancel()
        runEnd = Task { [weak self] in
            try? await Task.sleep(for: SeekRun.window)
            guard !Task.isCancelled else { return }
            self?.endRun()
        }
    }

    func endRun() {
        runEnd?.cancel()
        runEnd = nil
        run = SeekRun()
        feedback = nil
    }

    @discardableResult
    func beginHold() -> Bool {
        guard isReady, let rate = hold.begin(currentRate: player.rate) else { return false }
        player.rate = rate
        holding = true
        return true
    }

    func endHold() {
        guard hold.isHolding else { return }
        if let rate = hold.end(currentRate: player.rate) {
            player.rate = rate
        }
        holding = false
    }

    func setPictureInPicture(_ active: Bool) {
        pictureInPicture = active
        if active {
            endHold()
            endRun()
        }
    }
}

/// Adds double-tap seeking and press-and-hold 2× to AVPlayerViewController
/// without taking anything from its own controls.
///
/// The recognizers sit on the view that carries the controller's own tap for
/// showing and hiding the controls, found as the nearest ancestor of the
/// content overlay whose tap recognizer has the controller as its delegate.
/// That view holds both the video and the controls. AVKit moves it into its
/// full screen presentation, so the recognizers are attached again whenever
/// the overlay moves to a window.
///
/// - Touches on a `UIControl`, such as AVKit's skip, play, and menu buttons
///   and its timeline, never reach these recognizers, so the controls work
///   exactly as before, in the side regions too.
/// - The double tap only receives touches in the outer 35% of each side.
///   Other tap recognizers on the player's views, including the one that
///   toggles the controls, must wait for it to fail, so the first tap of a
///   double tap doesn't toggle the controls, and a lone tap toggles them once
///   the double tap fails. In the middle the double tap receives nothing, and
///   the system's taps there are unaffected.
/// - While a run of seeks is up, a single-tap recognizer takes over the sides
///   in the same way, so each further tap adds 10 seconds at once.
/// - The long press starts only while the video plays and anywhere but on a
///   control. Once it begins, UIKit fails the system's tap, so releasing
///   doesn't toggle the controls.
@MainActor
final class PlayerGestureRecognizers: NSObject, UIGestureRecognizerDelegate {
    private let model: PlayerGestureModel
    private let doubleTap = UITapGestureRecognizer()
    private let nextTap = UITapGestureRecognizer()
    private let hold = UILongPressGestureRecognizer()
    private weak var controller: AVPlayerViewController?
    private weak var overlay: UIView?

    init(model: PlayerGestureModel) {
        self.model = model
        super.init()
        doubleTap.numberOfTapsRequired = 2
        hold.minimumPressDuration = 0.5
        for recognizer in recognizers {
            recognizer.delegate = self
            recognizer.addTarget(self, action: #selector(handle(_:)))
        }
    }

    private var recognizers: [UIGestureRecognizer] { [doubleTap, nextTap, hold] }

    /// Attaches to the player's touch surface, or moves there if AVKit has
    /// rebuilt it. Call whenever the overlay moves to a window.
    func attach(to controller: AVPlayerViewController, overlay: UIView) {
        self.controller = controller
        self.overlay = overlay
        let surface = Self.touchSurface(from: overlay, controller: controller)
        guard doubleTap.view !== surface else { return }
        for recognizer in recognizers {
            recognizer.view?.removeGestureRecognizer(recognizer)
            surface.addGestureRecognizer(recognizer)
        }
    }

    static func touchSurface(from overlay: UIView, controller: AVPlayerViewController) -> UIView {
        var view: UIView? = overlay
        while let current = view {
            let ownsControlsTap = current.gestureRecognizers?.contains {
                $0 is UITapGestureRecognizer && ($0.delegate as AnyObject?) === controller
            } ?? false
            if ownsControlsTap { return current }
            if current === controller.view { break }
            view = current.superview
        }
        return controller.view
    }

    static func isOnControl(_ view: UIView?, within surface: UIView) -> Bool {
        var view = view
        while let current = view, current !== surface {
            if current is UIControl { return true }
            view = current.superview
        }
        return false
    }

    @objc private func handle(_ recognizer: UIGestureRecognizer) {
        guard let surface = recognizer.view else { return }
        if recognizer === hold {
            switch recognizer.state {
            case .began:
                updateVideoGeometry()
                model.beginHold()
            case .ended, .cancelled, .failed:
                model.endHold()
            default:
                break
            }
            return
        }
        guard recognizer.state == .ended else { return }
        let point = recognizer.location(in: surface)
        guard let direction = SeekRun.direction(atX: point.x, width: surface.bounds.width) else { return }
        updateVideoGeometry()
        model.seek(direction, at: overlay.map { recognizer.location(in: $0) })
    }

    private func updateVideoGeometry() {
        model.videoSize = model.session.player.currentItem?.presentationSize ?? .zero
        model.videoFillsPlayer = controller.map { $0.videoGravity != .resizeAspect } ?? false
    }

    // MARK: UIGestureRecognizerDelegate

    func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard let surface = recognizer.view, !model.pictureInPicture,
              !Self.isOnControl(touch.view, within: surface) else { return false }
        if recognizer === hold { return true }
        let point = touch.location(in: surface)
        guard SeekRun.direction(atX: point.x, width: surface.bounds.width) != nil else { return false }
        return recognizer === nextTap ? model.isSeeking : !model.isSeeking
    }

    func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
        recognizer === hold ? model.canHold : model.isReady
    }

    func gestureRecognizer(
        _ recognizer: UIGestureRecognizer,
        shouldBeRequiredToFailBy other: UIGestureRecognizer
    ) -> Bool {
        guard recognizer === doubleTap || recognizer === nextTap,
              other is UITapGestureRecognizer, other !== doubleTap, other !== nextTap,
              let surface = recognizer.view, let view = other.view,
              view.isDescendant(of: surface) else { return false }
        return !Self.isOnControl(view, within: surface)
    }
}

/// Hosts the seek indicator and the 2× pill inside the player's content
/// overlay, so they sit over the video and under AVKit's controls. It never
/// takes touches.
final class PlayerGestureOverlayView: UIView {
    var movedToWindow: ((PlayerGestureOverlayView) -> Void)?
    private let host: UIHostingController<PlayerGestureOverlay>

    init(model: PlayerGestureModel) {
        host = UIHostingController(rootView: PlayerGestureOverlay(model: model))
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        host.view.backgroundColor = .clear
        host.view.isUserInteractionEnabled = false
        host.safeAreaRegions = []
        host.view.translatesAutoresizingMaskIntoConstraints = false
        addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.leadingAnchor.constraint(equalTo: leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: trailingAnchor),
            host.view.topAnchor.constraint(equalTo: topAnchor),
            host.view.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { movedToWindow?(self) }
    }
}

struct PlayerGestureOverlay: View {
    let model: PlayerGestureModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { proxy in
            let video = videoRect(in: CGRect(origin: .zero, size: proxy.size))
            ZStack(alignment: .topLeading) {
                if let feedback = model.feedback {
                    SeekIndicator(feedback: feedback, origin: video.origin, reduceMotion: reduceMotion)
                        .frame(width: video.width, height: video.height)
                        .offset(x: video.minX, y: video.minY)
                        .id(feedback.direction)
                        .transition(.opacity)
                }
                if model.holding {
                    SpeedPill()
                        .frame(width: video.width)
                        .offset(x: video.minX, y: video.minY + 12)
                        .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: -8)))
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height, alignment: .topLeading)
            .animation(.easeOut(duration: 0.15), value: model.feedback?.direction)
            .animation(.easeOut(duration: 0.15), value: model.holding)
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        // Placed in UIKit's unmirrored coordinates, like the side regions.
        .environment(\.layoutDirection, .leftToRight)
    }

    private func videoRect(in bounds: CGRect) -> CGRect {
        let size = model.videoSize
        guard !model.videoFillsPlayer, size.width > 0, size.height > 0 else { return bounds }
        return AVMakeRect(aspectRatio: size, insideRect: bounds)
    }
}

/// The YouTube-style side indicator: a soft arc over that side of the video,
/// a ripple from the tap, chevrons, and the seconds of the run so far. The
/// label sits below the middle, clear of AVKit's skip buttons while its
/// controls show.
private struct SeekIndicator: View {
    let feedback: SeekFeedback
    /// The video's origin in the overlay, to place the ripple.
    let origin: CGPoint
    let reduceMotion: Bool

    var body: some View {
        GeometryReader { proxy in
            let size = proxy.size
            let regionWidth = size.width * SeekArc.widthFraction
            let centerX = feedback.direction == .forward ? size.width - regionWidth / 2 : regionWidth / 2
            ZStack(alignment: .topLeading) {
                SeekArc(direction: feedback.direction)
                    .fill(.white.opacity(0.16))
                if !reduceMotion {
                    let location = feedback.location.map { CGPoint(x: $0.x - origin.x, y: $0.y - origin.y) }
                        ?? CGPoint(x: centerX, y: size.height / 2)
                    Ripple(diameter: max(regionWidth, size.height * 0.6) * 1.4)
                        .position(location)
                        .id(feedback.pulse)
                        .frame(width: size.width, height: size.height)
                        .clipShape(SeekArc(direction: feedback.direction))
                }
                VStack(spacing: 6) {
                    Chevrons(direction: feedback.direction, pulse: feedback.pulse, animate: !reduceMotion)
                        .accessibilityHidden(true)
                    Text("\(feedback.seconds) seconds")
                        .font(.footnote.weight(.semibold))
                        .monospacedDigit()
                        .contentTransition(reduceMotion ? .identity : .numericText(value: Double(feedback.seconds)))
                        .animation(.easeOut(duration: 0.15), value: feedback.seconds)
                }
                .foregroundStyle(.white)
                .shadow(color: .black.opacity(0.5), radius: 2)
                .fixedSize()
                .position(x: centerX, y: min(size.height - 24, size.height / 2 + max(size.height / 4, 56)))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier(feedback.direction == .forward ? "seek-forward" : "seek-backward")
            }
        }
    }
}

/// A side of the video with a curved inner edge, widest at the middle.
struct SeekArc: Shape {
    static let widthFraction: CGFloat = 0.4
    let direction: SeekDirection

    func path(in rect: CGRect) -> Path {
        let width = rect.width * Self.widthFraction
        let bulge = width * 0.3
        var path = Path()
        switch direction {
        case .forward:
            let inner = rect.maxX - width
            path.move(to: CGPoint(x: rect.maxX, y: rect.minY))
            path.addLine(to: CGPoint(x: inner + bulge, y: rect.minY))
            path.addQuadCurve(to: CGPoint(x: inner + bulge, y: rect.maxY), control: CGPoint(x: inner - bulge, y: rect.midY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        case .backward:
            let inner = rect.minX + width
            path.move(to: CGPoint(x: rect.minX, y: rect.minY))
            path.addLine(to: CGPoint(x: inner - bulge, y: rect.minY))
            path.addQuadCurve(to: CGPoint(x: inner - bulge, y: rect.maxY), control: CGPoint(x: inner + bulge, y: rect.midY))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
        }
        path.closeSubpath()
        return path
    }
}

private struct Ripple: View {
    let diameter: CGFloat
    @State private var grown = false

    var body: some View {
        Circle()
            .fill(.white.opacity(grown ? 0 : 0.3))
            .frame(width: diameter, height: diameter)
            .scaleEffect(grown ? 1 : 0.15)
            .onAppear {
                withAnimation(.easeOut(duration: 0.45)) { grown = true }
            }
    }
}

/// Three chevrons pointing the way of the seek. Each tap sweeps them in that
/// direction, one after another.
private struct Chevrons: View {
    let direction: SeekDirection
    let pulse: Int
    let animate: Bool
    @State private var lit = 3

    var body: some View {
        HStack(spacing: 1) {
            ForEach(0..<3, id: \.self) { index in
                let order = direction == .forward ? index : 2 - index
                Image(systemName: direction == .forward ? "arrowtriangle.right.fill" : "arrowtriangle.left.fill")
                    .font(.caption.weight(.bold))
                    .opacity(order < lit ? 1 : 0.35)
            }
        }
        .task(id: pulse) {
            guard animate else { return }
            for step in 0...3 {
                withAnimation(.easeOut(duration: 0.1)) { lit = step }
                if step < 3 { try? await Task.sleep(for: .milliseconds(110)) }
            }
        }
    }
}

private struct SpeedPill: View {
    var body: some View {
        HStack(spacing: 4) {
            Text("2×")
            Image(systemName: "forward.fill")
                .imageScale(.small)
                .accessibilityHidden(true)
        }
        .font(.subheadline.weight(.semibold))
        .foregroundStyle(.white)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.black.opacity(0.55), in: .capsule)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("speed-pill")
    }
}
