import AVFoundation

/// One side of the call: 16 kHz mono 16-bit PCM in CAF, which stays readable up to its last write
/// if the process dies. Each buffer is placed by when it was heard, so a gap is written as silence.
public final class TrackWriter: @unchecked Sendable {
    public static let rate = 16_000.0

    private let side: Side
    private let zero: TimeInterval
    private let events: @Sendable (CaptureEvent) -> Void
    private let file: AVAudioFile
    private let format: AVAudioFormat
    private var converter: AVAudioConverter?
    private var first: TimeInterval?
    private var frames = 0
    /// The audio callbacks of one side and its teardown, one at a time.
    private let lock = NSLock()
    private var closed = false

    public init(_ url: URL, side: Side, zero: TimeInterval, events: @escaping @Sendable (CaptureEvent) -> Void) throws {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: Self.rate, AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
        ]
        self.side = side
        self.zero = zero
        self.events = events
        file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        format = file.processingFormat
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    public func write(_ buffer: AVAudioPCMBuffer, hostTime: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        guard !closed, buffer.frameLength > 0 else { return }
        let heardAt = AVAudioTime.seconds(forHostTime: hostTime)
        if first == nil {
            first = heardAt
            events(.started(side, offset: max(0, heardAt - zero)))
        }
        guard let converted = convert(buffer) else { return }
        let pad = padFrames(expected: Double(frames) / Self.rate, arrived: heardAt - first!, rate: Self.rate)
        if pad > 0, let silence = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(pad)) {
            silence.frameLength = silence.frameCapacity
            memset(silence.floatChannelData![0], 0, pad * MemoryLayout<Float>.size)
            append(silence)
        }
        append(converted)
        let samples = UnsafeBufferPointer(start: converted.floatChannelData![0], count: Int(converted.frameLength))
        events(.level(side, samples.reduce(0) { max($0, abs($1)) }))
    }

    public func close() {
        lock.lock()
        defer { lock.unlock() }
        closed = true
        file.close()
    }

    private func append(_ buffer: AVAudioPCMBuffer) {
        do {
            try file.write(from: buffer)
            frames += Int(buffer.frameLength)
        } catch {
            // A full disk shows as a side that goes silent; the other side is still worth keeping.
            FileHandle.standardError.write(Data("\nbrain meet: could not write the \(side.rawValue) side: \(error.localizedDescription)\n".utf8))
        }
    }

    /// The device's format to the track's. The converter is rebuilt when the device changes.
    private func convert(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        if converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: format)
        }
        guard let converter else { return nil }
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * Self.rate / buffer.format.sampleRate) + 32
        guard let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: capacity) else { return nil }
        var given = false
        var failure: NSError?
        converter.convert(to: out, error: &failure) { _, status in
            if given {
                status.pointee = .noDataNow
                return nil
            }
            given = true
            status.pointee = .haveData
            return buffer
        }
        return failure == nil && out.frameLength > 0 ? out : nil
    }
}
