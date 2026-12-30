import Foundation

/// What each side has delivered during a check.
private final class Levels: @unchecked Sendable {
    private let lock = NSLock()
    private var peaks: [Side: [Float]] = [:]
    private var devices: [Side: String] = [:]

    func note(_ event: CaptureEvent) {
        lock.withLock {
            switch event {
            case .level(let side, let peak): peaks[side, default: []].append(peak)
            case .device(let side, let name): devices[side] = name
            // Six seconds is too short to tell a wrong rate, and unusable buffers show as silent.
            case .garbled: break
            case .started: break
            }
        }
    }

    func report(_ side: Side) -> (heard: Bool, device: String) {
        lock.withLock { (heard(peaks[side] ?? []), devices[side] ?? "no device") }
    }
}

/// `brain meet check`: records a few seconds while another program plays a sound, and says whether
/// each side was heard. The audio is deleted however this ends.
public func check(
    terminal: Terminal, capture: Capture, prepare: @Sendable () async throws -> Void = {},
    playSound: @escaping @Sendable () async throws -> Void,
    pause: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
) async -> Int32 {
    guard terminal.interactive else {
        terminal.say("brain meet check records, so run it in a terminal.")
        return 1
    }
    // What a call needs is fetched ahead of it.
    do {
        try await prepare()
    } catch {
        terminal.say("brain meet check could not fetch what transcription needs: \(error.localizedDescription)")
        return 1
    }
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("brain-meet-check-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: folder) }
    let levels = Levels()
    do {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        terminal.say("Checking for 6 seconds. Say a few words now.")
        try await capture.start(
            you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
            events: { levels.note($0) })
    } catch {
        terminal.say("brain meet check failed: \(error.localizedDescription)")
        return 1
    }

    // The first of: the sounds played out, or Ctrl-C.
    let keys = terminal.keys()
    let interrupted = await withTaskGroup(of: Bool.self) { group in
        group.addTask {
            for await key in keys where key == .keep { return true }
            // No key is coming; only the other task ends the check.
            await pause(.seconds(60))
            return false
        }
        group.addTask {
            for _ in 0..<3 {
                await pause(.seconds(1))
                try? await playSound()
            }
            await pause(.seconds(2))
            return false
        }
        let first = await group.next() ?? false
        terminal.stopListening()
        group.cancelAll()
        return first
    }
    await capture.stop()
    if interrupted { return 130 }

    var good = true
    for side in [Side.you, Side.them] {
        let result = levels.report(side)
        terminal.say(result.heard ? "\(side.rawValue): heard (\(result.device))" : "\(side.rawValue): SILENT (\(result.device))")
        good = good && result.heard
    }
    if !good {
        terminal.say("A silent side usually means this terminal lacks a permission: \(permissionHint).")
    }
    return good ? 0 : 1
}
