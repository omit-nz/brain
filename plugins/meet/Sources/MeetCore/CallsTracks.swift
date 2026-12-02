import AVFoundation
import Foundation

/// One audio track of a recorded call.
public struct TrackInfo: Equatable, Sendable {
    public let seconds: TimeInterval
    public let peak: Float

    public init(seconds: TimeInterval, peak: Float) {
        self.seconds = seconds
        self.peak = peak
    }
}

/// The iPhone's two-track file keeps your side first and the far end second.
public let youTrack = 0

public protocol TrackSplitter: Sendable {
    /// Writes `you.caf` and `them.caf` into the folder, only when the file holds exactly two audio tracks,
    /// and returns what it found either way.
    func split(_ file: URL, into folder: URL) async throws -> [TrackInfo]
}

public struct AVTrackSplitter: TrackSplitter {
    public init() {}

    public func split(_ file: URL, into folder: URL) async throws -> [TrackInfo] {
        let asset = AVURLAsset(url: file)
        let tracks = try await asset.loadTracks(withMediaType: .audio)
        guard tracks.count == 2 else {
            var found: [TrackInfo] = []
            for track in tracks { found.append(TrackInfo(seconds: try await track.load(.timeRange).duration.seconds, peak: 0)) }
            return found
        }
        var infos: [TrackInfo] = []
        for (index, track) in tracks.enumerated() {
            let name = index == youTrack ? "you.caf" : "them.caf"
            infos.append(try await copy(track, of: asset, to: folder.appendingPathComponent(name)))
        }
        return infos
    }

    private func copy(_ track: AVAssetTrack, of asset: AVAsset, to url: URL) async throws -> TrackInfo {
        let reader = try AVAssetReader(asset: asset)
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsNonInterleaved: false, AVLinearPCMIsBigEndianKey: false,
        ]
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: settings)
        reader.add(output)
        guard reader.startReading() else { throw reader.error ?? CocoaError(.fileReadUnknown) }
        var file: AVAudioFile?
        var frames: AVAudioFramePosition = 0
        var rate = 0.0
        var peak: Float = 0
        while let buffer = output.copyNextSampleBuffer() {
            guard let description = CMSampleBufferGetFormatDescription(buffer) else { continue }
            let format = AVAudioFormat(cmAudioFormatDescription: description)
            let count = AVAudioFrameCount(CMSampleBufferGetNumSamples(buffer))
            guard count > 0, let pcm = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: count) else { continue }
            pcm.frameLength = count
            guard CMSampleBufferCopyPCMDataIntoAudioBufferList(buffer, at: 0, frameCount: Int32(count), into: pcm.mutableAudioBufferList) == noErr else {
                throw CocoaError(.fileReadCorruptFile)
            }
            if file == nil {
                file = try AVAudioFile(forWriting: url, settings: format.settings, commonFormat: .pcmFormatFloat32, interleaved: format.isInterleaved)
                rate = format.sampleRate
            }
            try file?.write(from: pcm)
            frames += AVAudioFramePosition(count)
            if let samples = pcm.floatChannelData {
                // An interleaved buffer holds every channel in its first pointer.
                let (lanes, length) = format.isInterleaved ? (1, Int(count) * Int(format.channelCount)) : (Int(format.channelCount), Int(count))
                for lane in 0..<lanes {
                    for i in 0..<length { peak = max(peak, abs(samples[lane][i])) }
                }
            }
        }
        if reader.status == .failed { throw reader.error ?? CocoaError(.fileReadUnknown) }
        if file == nil { try? Data().write(to: url) }
        return TrackInfo(seconds: rate > 0 ? Double(frames) / rate : 0, peak: peak)
    }
}
