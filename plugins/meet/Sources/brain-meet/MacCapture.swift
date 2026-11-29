import AVFoundation
import CoreAudio
import MeetCore

struct NoMicrophone: LocalizedError {
    var errorDescription: String? {
        "brain meet may not use the microphone: allow it for this terminal in System Settings, Privacy & Security, Microphone"
    }
}

/// The microphone and the Mac's own sound, each to its track. A change of input or output restarts
/// that side; the track pads the gap.
final class MacCapture: Capture, @unchecked Sendable {
    /// Every start, restart and stop, one at a time.
    private let queue = DispatchQueue(label: "nz.omit.brain.meet.capture")
    private var engine: AVAudioEngine?
    private var others = SystemAudio()
    private var tracks: [Side: TrackWriter] = [:]
    private var events: (@Sendable (CaptureEvent) -> Void)?
    private var observer: NSObjectProtocol?
    private var listener: AudioObjectPropertyListenerBlock?

    func start(you: URL, them: URL, events: @escaping @Sendable (CaptureEvent) -> Void) async throws {
        // A refused microphone records silence rather than failing, so it is asked about first.
        guard await AVCaptureDevice.requestAccess(for: .audio) else { throw NoMicrophone() }
        try queue.sync {
            let zero = AVAudioTime.seconds(forHostTime: mach_absolute_time())
            self.events = events
            tracks = [
                .you: try TrackWriter(you, side: .you, zero: zero, events: events),
                .them: try TrackWriter(them, side: .them, zero: zero, events: events),
            ]
            do {
                try startMicrophone()
                try startOthers()
                watchDevices()
            } catch {
                teardown()
                throw error
            }
        }
    }

    func stop() async {
        queue.sync { teardown() }
    }

    private func startMicrophone() throws {
        guard let track = tracks[.you] else { return }
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw AudioError(what: "finding a microphone", status: kAudioHardwareBadDeviceError)
        }
        input.installTap(onBus: 0, bufferSize: 4096, format: format) { buffer, when in
            track.write(buffer, hostTime: when.isHostTimeValid ? when.hostTime : mach_absolute_time())
        }
        engine.prepare()
        try engine.start()
        self.engine = engine
        let device = (try? defaultDevice(kAudioHardwarePropertyDefaultInputDevice)).flatMap { string($0, kAudioObjectPropertyName) }
        events?(.device(.you, device ?? "the default microphone"))
        observer = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil) { [weak self] _ in
            self?.restart(.you)
        }
    }

    private func startOthers() throws {
        guard let track = tracks[.them] else { return }
        events?(.device(.them, try others.start(into: track)))
    }

    private func watchDevices() {
        let listener: AudioObjectPropertyListenerBlock = { [weak self] _, _ in self?.restart(.them) }
        var property = address(kAudioHardwarePropertyDefaultOutputDevice)
        AudioObjectAddPropertyListenerBlock(system, &property, queue, listener)
        self.listener = listener
    }

    private func restart(_ side: Side) {
        queue.async { [self] in
            guard !tracks.isEmpty else { return }
            do {
                switch side {
                case .you:
                    stopMicrophone()
                    try startMicrophone()
                case .them:
                    others.stop()
                    try startOthers()
                }
            } catch {
                // The silence warning is what the person sees; the other side carries on.
                FileHandle.standardError.write(Data("\nbrain meet: the \(side.rawValue) side did not restart: \(error.localizedDescription)\n".utf8))
            }
        }
    }

    private func stopMicrophone() {
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        engine?.inputNode.removeTap(onBus: 0)
        engine?.stop()
        engine = nil
    }

    private func teardown() {
        if let listener {
            var property = address(kAudioHardwarePropertyDefaultOutputDevice)
            AudioObjectRemovePropertyListenerBlock(system, &property, queue, listener)
            self.listener = nil
        }
        stopMicrophone()
        others.stop()
        others = SystemAudio()
        tracks.values.forEach { $0.close() }
        tracks = [:]
        events = nil
    }
}
