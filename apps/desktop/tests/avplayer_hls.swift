// AVPlayer's HTTP loading requires a running main event loop. This test
// executable runs on the main thread with an offscreen AVPlayerLayer.
// With --audio-only, the streams carry no video (Flick decodes it itself),
// and the checks leave the picture out.
import AVFoundation
import Foundation
import VideoToolbox

let audioOnly = CommandLine.arguments.contains("--audio-only")

func wait(_ label: String, _ player: AVPlayer, _ test: () -> Bool) throws {
    let deadline = Date().addingTimeInterval(10)
    while Date() < deadline {
        if let error = player.currentItem?.error {
            throw error
        }
        if test() {
            return
        }
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    }
    throw NSError(domain: "FlickAVPlayerHLS", code: 1, userInfo: [
        NSLocalizedDescriptionKey: "\(label): timed out at \(player.currentTime().seconds)s",
    ])
}

func check(url: URL) throws {
    let item = AVPlayerItem(url: url)
    let output = AVPlayerItemVideoOutput(pixelBufferAttributes: nil)
    item.add(output)
    let player = AVPlayer(playerItem: item)
    let layer = AVPlayerLayer(player: player)
    func hasPicture() -> Bool {
        if audioOnly {
            return true
        }
        let time = output.itemTime(forHostTime: CACurrentMediaTime())
        return output.hasNewPixelBuffer(forItemTime: time)
            && output.copyPixelBuffer(forItemTime: time, itemTimeForDisplay: nil) != nil
    }
    player.isMuted = true
    player.play()
    try wait("ready", player) { item.status == .readyToPlay }
    try wait("playing", player) {
        player.currentTime().seconds > 2 && (audioOnly || layer.isReadyForDisplay) && hasPicture()
    }
    try wait("audio enabled", player) {
        item.tracks.contains { $0.isEnabled && $0.assetTrack?.mediaType == .audio }
    }
    player.pause()
    let target = item.duration.seconds * 0.7
    var completed = false
    let time = CMTime(seconds: target, preferredTimescale: 600)
    player.seek(to: time, toleranceBefore: .zero, toleranceAfter: .zero) { finished in
        completed = finished
    }
    try wait("seek to \(target)s", player) {
        completed && abs(player.currentTime().seconds - target) < 0.5
    }
    player.play()
    try wait("playing after seek", player) {
        player.currentTime().seconds > target + 1 && hasPicture()
    }
    // Audio tracks served as alternate renditions: switch to each in
    // turn, last first, and play on; then seek after a switch.
    if let group = item.asset.mediaSelectionGroup(forMediaCharacteristic: .audible),
       group.options.count > 1 {
        player.seek(to: CMTime(seconds: item.duration.seconds * 0.2, preferredTimescale: 600))
        for option in group.options.reversed() {
            let from = player.currentTime().seconds
            item.select(option, in: group)
            try wait("switch to \(option.displayName)", player) {
                item.currentMediaSelection.selectedMediaOption(in: group) == option
                    && player.currentTime().seconds > from + 1 && hasPicture()
                    && item.tracks.contains { $0.isEnabled && $0.assetTrack?.mediaType == .audio }
            }
        }
        let back = item.duration.seconds * 0.1
        var done = false
        player.seek(to: CMTime(seconds: back, preferredTimescale: 600),
                    toleranceBefore: .zero, toleranceAfter: .zero) { finished in done = finished }
        try wait("seek after a switch", player) { done }
        try wait("playing after a switch and a seek", player) {
            player.currentTime().seconds > back + 1 && hasPicture()
        }
        print("switched \(group.options.count) audio renditions")
    }
    // Sound alone plays to its end, where AVPlayer would stall if the
    // playlist ran on past the sound.
    if audioOnly {
        let end = item.duration.seconds
        var near = false
        player.seek(to: CMTime(seconds: max(0, end - 1.5), preferredTimescale: 600),
                    toleranceBefore: .zero, toleranceAfter: .zero) { finished in near = finished }
        try wait("seek near the end", player) { near }
        player.play()
        try wait("play to the end at \(end)s", player) {
            player.timeControlStatus == .paused && player.currentTime().seconds >= end - 0.5
        }
        print("ended at \(player.currentTime().seconds) of \(end) s")
    }
}

VTRegisterSupplementalVideoDecoderIfAvailable(kCMVideoCodecType_VP9)
do {
    for argument in CommandLine.arguments.dropFirst() where argument != "--audio-only" {
        try check(url: URL(string: argument)!)
    }
} catch {
    FileHandle.standardError.write(Data("\(error)\n".utf8))
    exit(1)
}
