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
    private var rate = RateWatch()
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
        watch(at: heardAt, seconds: Double(buffer.frameLength) / buffer.format.sampleRate)
        guard let converted = convert(voice(buffer)) else { return }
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

    /// The side is being started again on whatever device is there now.
    public func restarted() {
        lock.lock()
        defer { lock.unlock() }
        guard !closed, let wrong = rate.restart() else { return }
        events(.garbled(side, wrong))
    }

    /// What one call from a capture device holds, said to be in `format`.
    public func write(_ list: UnsafePointer<AudioBufferList>, format: AVAudioFormat, hostTime: UInt64) {
        // An empty call holds no sound, which is not the same as sound that cannot be read.
        guard list.pointee.mBuffers.mDataByteSize > 0 else { return }
        guard let buffer = AVAudioPCMBuffer(pcmFormat: format, bufferListNoCopy: list, deallocator: nil) else {
            unusable(hostTime: hostTime)
            return
        }
        write(buffer, hostTime: hostTime)
    }

    /// A buffer arrived that could not be read as sound.
    func unusable(hostTime: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        guard !closed else { return }
        watch(at: AVAudioTime.seconds(forHostTime: hostTime), seconds: nil)
    }

    /// Only the other side: its rate is read once and can go stale, while the microphone's buffers
    /// each carry their own.
    private func watch(at: TimeInterval, seconds: TimeInterval?) {
        guard side == .them, let wrong = rate.note(at: at, seconds: seconds) else { return }
        events(.garbled(side, wrong))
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

    /// A microphone under voice processing arrives as many channels with the voice on the first,
    /// and the converter turns more than two channels into silence. Stereo and mono are left to it.
    private func voice(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer {
        guard buffer.format.channelCount > 2, let source = buffer.floatChannelData,
            let mono = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: buffer.format.sampleRate, channels: 1, interleaved: false),
            let first = AVAudioPCMBuffer(pcmFormat: mono, frameCapacity: buffer.frameLength)
        else { return buffer }
        first.frameLength = buffer.frameLength
        memcpy(first.floatChannelData![0], source[0], Int(buffer.frameLength) * MemoryLayout<Float>.size)
        return first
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
