// Decodes a local fragmented MP4 with AVAssetReader, through the decoders
// AVPlayer uses, and prints when each beep starts in the first audio track
// ("audio <seconds>") and when each white frame appears in the video
// ("video <seconds>"), for checking audio and video line up.
import AVFoundation
import CoreMedia
import Foundation

func load(_ asset: AVURLAsset, _ type: AVMediaType) -> AVAssetTrack? {
    let done = DispatchSemaphore(value: 0)
    var track: AVAssetTrack?
    Task {
        track = try? await asset.loadTracks(withMediaType: type).first
        done.signal()
    }
    done.wait()
    return track
}

let asset = AVURLAsset(url: URL(fileURLWithPath: CommandLine.arguments[1]))
guard let audio = load(asset, .audio), let video = load(asset, .video) else {
    FileHandle.standardError.write(Data("missing a track\n".utf8))
    exit(1)
}

let audioReader = try AVAssetReader(asset: asset)
let audioOutput = AVAssetReaderTrackOutput(track: audio, outputSettings: [
    AVFormatIDKey: kAudioFormatLinearPCM,
    AVLinearPCMBitDepthKey: 32,
    AVLinearPCMIsFloatKey: true,
    AVLinearPCMIsNonInterleaved: false,
    AVLinearPCMIsBigEndianKey: false,
])
audioReader.add(audioOutput)
audioReader.startReading()
var quiet = Int.max
while let buffer = audioOutput.copyNextSampleBuffer() {
    guard let description = CMSampleBufferGetFormatDescription(buffer),
          let format = CMAudioFormatDescriptionGetStreamBasicDescription(description)?.pointee,
          let block = CMSampleBufferGetDataBuffer(buffer) else { continue }
    let channels = Int(format.mChannelsPerFrame)
    let start = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(buffer))
    var length = 0
    var pointer: UnsafeMutablePointer<CChar>?
    CMBlockBufferGetDataPointer(block, atOffset: 0, lengthAtOffsetOut: nil,
                                totalLengthOut: &length, dataPointerOut: &pointer)
    let samples = UnsafeRawPointer(pointer!).assumingMemoryBound(to: Float.self)
    for frame in 0..<CMSampleBufferGetNumSamples(buffer) {
        let loud = (0..<channels).contains { abs(samples[frame * channels + $0]) > 0.05 }
        if loud {
            if quiet > Int(format.mSampleRate / 10) {
                print("audio \(start + Double(frame) / format.mSampleRate)")
            }
            quiet = 0
        } else if quiet < Int.max {
            quiet += 1
        }
    }
}

let videoReader = try AVAssetReader(asset: asset)
let videoOutput = AVAssetReaderTrackOutput(track: video, outputSettings: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
])
videoReader.add(videoOutput)
videoReader.startReading()
var bright = false
while let buffer = videoOutput.copyNextSampleBuffer() {
    guard let image = CMSampleBufferGetImageBuffer(buffer) else { continue }
    CVPixelBufferLockBaseAddress(image, .readOnly)
    let luma = CVPixelBufferGetBaseAddressOfPlane(image, 0)!.assumingMemoryBound(to: UInt8.self)
    let stride = CVPixelBufferGetBytesPerRowOfPlane(image, 0)
    let middle = Int(luma[CVPixelBufferGetHeightOfPlane(image, 0) / 2 * stride
        + CVPixelBufferGetWidthOfPlane(image, 0) / 2])
    CVPixelBufferUnlockBaseAddress(image, .readOnly)
    if middle > 128 && !bright {
        print("video \(CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(buffer)))")
    }
    bright = middle > 128
}
if audioReader.status == .failed || videoReader.status == .failed {
    FileHandle.standardError.write(Data("reading failed\n".utf8))
    exit(1)
}
