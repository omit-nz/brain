import AVFoundation
import MeetCore

/// What each side has delivered so far.
private final class Heard: @unchecked Sendable {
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
        lock.withLock { (MeetCore.heard(peaks[side] ?? []), devices[side] ?? "no device") }
    }
}

/// Records a few seconds while another program plays a sound, and says whether each side was heard.
/// The audio is deleted however this ends.
func runCheck() async -> Int32 {
    guard isatty(STDIN_FILENO) == 1 else {
        print("brain meet check records, so run it in a terminal.")
        return 1
    }
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("brain-meet-check-\(UUID().uuidString)")
    signal(SIGINT, SIG_IGN)
    let interrupted = DispatchSource.makeSignalSource(signal: SIGINT, queue: .global())
    interrupted.setEventHandler {
        try? FileManager.default.removeItem(at: folder)
        exit(130)
    }
    interrupted.resume()
    defer { try? FileManager.default.removeItem(at: folder) }
    do {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let heard = Heard()
        let capture = MacCapture()
        print("Checking for 6 seconds. Say a few words now.")
        try await capture.start(
            you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
            events: { heard.note($0) })
        // From another program, since the tap leaves this one out.
        for _ in 0..<3 {
            try await Task.sleep(for: .seconds(1))
            let player = Process()
            player.executableURL = URL(fileURLWithPath: "/usr/bin/afplay")
            player.arguments = ["/System/Library/Sounds/Glass.aiff"]
            try player.run()
            player.waitUntilExit()
        }
        try await Task.sleep(for: .seconds(2))
        await capture.stop()
        var good = true
        for side in [Side.you, Side.them] {
            let result = heard.report(side)
            print(result.heard ? "\(side.rawValue): heard (\(result.device))" : "\(side.rawValue): SILENT (\(result.device))")
            good = good && result.heard
        }
        if !good {
            print("A silent side usually means this terminal lacks a permission: System Settings, Privacy & Security, Microphone, and Screen & System Audio Recording.")
        }
        return good ? 0 : 1
    } catch {
        print("brain meet check failed: \(error.localizedDescription)")
        return 1
    }
}
