import Foundation

/// The macOS permissions brain asks for, each with the System Settings pane that holds it.
public enum Permission: CaseIterable, Sendable {
    case microphone, systemAudio, fullDiskAccess

    /// What recording a call asks for. Full Disk Access is asked only when the person turns on call notes.
    public static let recording: [Permission] = [.microphone, .systemAudio]
    public static let callNotes: [Permission] = [.fullDiskAccess]

    public var pane: URL {
        let pane =
            switch self {
            case .microphone: "Privacy_Microphone"
            case .systemAudio: "Privacy_AudioCapture"
            case .fullDiskAccess: "Privacy_AllFiles"
            }
        return URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)")!
    }

    public var name: String {
        switch self {
        case .microphone: "Microphone"
        case .systemAudio: "System Audio Recording"
        case .fullDiskAccess: "Full Disk Access"
        }
    }

    /// What a person does in the permission's list. `holder` is the app macOS charges the permission to.
    public func steps(holder: String) -> [String] {
        self == .microphone ? ["Switch it on"] : ["Drag \(holder) into \(name)", "Then switch it on"]
    }

    /// Said mid-call about a side that has made no sound yet: a quiet side is not proof of a missing permission.
    public func quiet(holder: String) -> String {
        switch self {
        case .microphone: "Nothing heard from you yet. If you have been talking, check Microphone is switched on for \(holder) in System Settings, Privacy & Security."
        case .systemAudio: "Nothing heard from the other side yet. If they have been talking, check System Audio Recording is switched on for \(holder) in System Settings, Privacy & Security."
        case .fullDiskAccess: "Nothing read from Notes yet. Check Full Disk Access is switched on for \(holder) in System Settings, Privacy & Security."
        }
    }

    /// Said when the permission is not working.
    public func missing(holder: String) -> String {
        switch self {
        case .microphone: "No sound from you: switch \(holder) on under Microphone in System Settings, Privacy & Security."
        case .systemAudio: "No sound from the call: switch \(holder) on under System Audio Recording in System Settings, Privacy & Security."
        case .fullDiskAccess: "brain cannot read your recorded calls: switch \(holder) on under Full Disk Access in System Settings, Privacy & Security, then open it again."
        }
    }

    /// The panel's words while it waits for the person.
    var waiting: String {
        self == .systemAudio ? "Listening for a test tone" : "Waiting for you to switch it on"
    }

    var checking: String {
        switch self {
        case .microphone: "Checking the microphone"
        case .systemAudio: "Playing a short tone"
        case .fullDiskAccess: "Checking it can read your calls"
        }
    }

    func notOn(holder: String) -> String {
        switch self {
        case .microphone: "Not on yet. Check Microphone is switched on for \(holder)."
        case .systemAudio: "No tone yet. Check \(holder) is switched on and your sound is up."
        case .fullDiskAccess: "Not on yet. Check \(holder) is switched on, then open it again: macOS reads this permission when an app starts."
        }
    }

    func alreadyOn(holder: String) -> String {
        self == .fullDiskAccess
            ? "Nothing to do. \(holder) can already read your recorded calls."
            : "Nothing to do. \(holder) can already hear your calls."
    }
}

/// What one test of system audio found.
public enum Verdict: Equatable, Sendable {
    case granted
    /// The sound played and nothing came back: the permission is off or brain is not in the list.
    case notHeard
    /// The output is muted, so the test says nothing either way.
    case soundOff
    /// The listening or the sound could not start, so the test says nothing about the permission.
    case couldNotTest
}

/// Plays a sound from another program and listens for it through the tap, the one test of system
/// audio there is: macOS delivers silence, not an error, when the permission is off.
public func testSystemAudio(
    capture: Capture, outputAudible: @Sendable () -> Bool, playSound: @escaping @Sendable () async throws -> Void,
    pause: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
) async -> Verdict {
    guard outputAudible() else { return .soundOff }
    sweepLeftovers()
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("brain-meet-test-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: folder) }
    let levels = Levels()
    do {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try await capture.start(
            you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
            events: { levels.note($0) })
    } catch {
        return .couldNotTest
    }
    await pause(.milliseconds(300))
    var played = true
    do { try await playSound() } catch { played = false }
    await pause(.milliseconds(500))
    await capture.stop()
    guard played else { return .couldNotTest }
    return levels.report(.them).heard ? .granted : .notHeard
}

/// Removes the audio of a test or check that was cut off (Ctrl-C, a closed panel), which no cleanup of its own ran for. A
/// folder under ten minutes old may belong to a test running now.
func sweepLeftovers(now: Date = Date()) {
    let temporary = FileManager.default.temporaryDirectory
    for name in (try? FileManager.default.contentsOfDirectory(atPath: temporary.path)) ?? []
    where name.hasPrefix("brain-meet-test-") || name.hasPrefix("brain-meet-check-") {
        let folder = temporary.appendingPathComponent(name)
        let modified = (try? FileManager.default.attributesOfItem(atPath: folder.path))?[.modificationDate] as? Date
        if let modified, now.timeIntervalSince(modified) > 600 { try? FileManager.default.removeItem(at: folder) }
    }
}
