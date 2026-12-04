import Foundation

public enum Side: String, Codable, Sendable {
    case you, them
}

public enum CaptureEvent: Sendable {
    /// The loudest sample of one buffer, 0 to 1.
    case level(Side, Float)
    /// Seconds from the start of the recording to a side's first buffer.
    case started(Side, offset: TimeInterval)
    /// The device a side is listening to, at the start and after every change.
    case device(Side, String)
}

/// Both sides of a call, each to its own file.
public protocol Capture: Sendable {
    func start(you: URL, them: URL, events: @escaping @Sendable (CaptureEvent) -> Void) async throws
    func stop() async
}

/// Whether any buffer peaked above the noise of an open, silent input.
public func heard(_ peaks: [Float], threshold: Float = 0.01) -> Bool {
    peaks.contains { $0 > threshold }
}

/// How many silent frames bring a track up to the moment a buffer arrived, so both sides stay on
/// one clock across a device change or a dropped buffer. Under a tenth of a second is jitter.
public func padFrames(expected: TimeInterval, arrived: TimeInterval, rate: Double) -> Int {
    let gap = arrived - expected
    return gap < 0.1 ? 0 : Int((gap * rate).rounded())
}

/// What each side has delivered during a check.
final class Levels: @unchecked Sendable {
    private let lock = NSLock()
    private var peaks: [Side: [Float]] = [:]
    private var devices: [Side: String] = [:]

    func note(_ event: CaptureEvent) {
        lock.withLock {
            switch event {
            case .level(let side, let peak): peaks[side, default: []].append(peak)
            case .device(let side, let name): devices[side] = name
            case .started: break
            }
        }
    }

    func report(_ side: Side) -> (heard: Bool, device: String) {
        lock.withLock { (heard(peaks[side] ?? []), devices[side] ?? "no device") }
    }
}
