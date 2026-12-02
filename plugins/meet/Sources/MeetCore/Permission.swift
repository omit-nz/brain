import Foundation

/// The macOS permissions brain asks for, each with the System Settings pane that holds it.
public enum Permission: CaseIterable, Sendable {
    case microphone, systemAudio

    public var pane: URL {
        let pane = self == .microphone ? "Privacy_Microphone" : "Privacy_AudioCapture"
        return URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)")!
    }

    public var name: String {
        self == .microphone ? "Microphone" : "System Audio Recording"
    }

    /// What a person does in the permission's list.
    public var steps: [String] {
        self == .microphone ? ["Switch it on"] : ["Drag brain into \(name)", "Then switch it on"]
    }

    /// Said mid-call about a side that has made no sound yet: a quiet side is not proof of a missing permission.
    public var quiet: String {
        switch self {
        case .microphone: "brain has heard nothing from you yet. If you have been talking, check Microphone in System Settings, Privacy & Security."
        case .systemAudio: "brain has heard nothing from the other side yet. If they have been talking, check System Audio Recording in System Settings, Privacy & Security."
        }
    }

    /// Said when the permission is not working.
    public var missing: String {
        switch self {
        case .microphone: "brain cannot hear you. Switch brain on under Microphone in System Settings, Privacy & Security."
        case .systemAudio: "brain cannot hear the call. Switch brain on under System Audio Recording in System Settings, Privacy & Security."
        }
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
