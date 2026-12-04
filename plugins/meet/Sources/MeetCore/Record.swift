import Foundation

/// What the person pressed: Enter, `d` then Enter, or Ctrl-C and a closed window.
public enum Key: Sendable {
    case stop, discard, keep
}

public protocol Terminal: Sendable {
    var interactive: Bool { get }
    func say(_ line: String)
    func ask(_ prompt: String) -> String?
    /// One line rewritten in place while recording.
    func status(_ line: String)
    /// The keys pressed while recording. Ctrl-C and a closing window are keys until `stopListening`.
    func keys() -> AsyncStream<Key>
    func stopListening()
}

/// Turns a session's audio into its note.
public protocol Finisher: Sendable {
    func finish(_ folder: URL, _ session: Session) async throws -> URL
}

/// Notices a side that has had nothing to say for fifteen seconds.
public struct SilenceWatch {
    private var lastHeard: [Side: TimeInterval]

    public init(start: TimeInterval) {
        lastHeard = [.you: start, .them: start]
    }

    public mutating func note(_ side: Side, peak: Float, at: TimeInterval) {
        if heard([peak]) { lastHeard[side] = at }
    }

    public func tick(at: TimeInterval) -> [Side] {
        [Side.you, Side.them].filter { at - (lastHeard[$0] ?? at) >= 15 }
    }
}

private enum Message: Sendable {
    case capture(CaptureEvent)
    case key(Key)
    case tick
}

private let sayThis = "Say this to them: \"\(consentLine)\""

/// What brain asks macOS about before a call, and how it opens the pane that fixes it.
public struct Permissions: Sendable {
    public var micStatus: @Sendable () -> MicStatus
    /// Asks macOS for the microphone, which shows its own question the first time.
    public var requestMicrophone: @Sendable () async -> MicStatus
    public var testSystemAudio: @Sendable () async -> Verdict
    public var openPane: @Sendable (Permission) -> Void
    /// The app macOS charges the microphone and system audio to: brain's own app, or the terminal it runs in.
    public var holder: String
    /// Names the recorder's build and its holder. A grant is trusted for a week on the same build, then tested again: macOS can lose or
    /// revoke it without brain knowing.
    public var build: String

    public init(
        micStatus: @escaping @Sendable () -> MicStatus, requestMicrophone: @escaping @Sendable () async -> MicStatus, testSystemAudio: @escaping @Sendable () async -> Verdict,
        openPane: @escaping @Sendable (Permission) -> Void, holder: String, build: String
    ) {
        self.micStatus = micStatus
        self.requestMicrophone = requestMicrophone
        self.testSystemAudio = testSystemAudio
        self.openPane = openPane
        self.holder = holder
        self.build = build
    }
}

/// `brain meet`: asks for consent, records until told to stop, and writes the call up.
public func record(
    env: Env, terminal: Terminal, capture: Capture, finisher: Finisher, permissions: Permissions,
    now: @escaping @Sendable () -> Date, tick: Duration = .seconds(1)
) async -> Int32 {
    guard terminal.interactive else {
        terminal.say("brain meet asks for consent, so run it in a terminal.")
        return 1
    }
    if let code = await checkPermissions(permissions, env: env, terminal: terminal, now: now()) { return code }
    expire(in: env.work, now: now())
    for folder in unfinished(in: env.work) {
        let when = (try? Session.read(folder)).map { $0.started.formatted(date: .abbreviated, time: .shortened) } ?? "an unknown time"
        if yes(terminal.ask("A recording from \(when) was never written up. Transcribe it now? [y/N] ")) {
            _ = await writeUp(folder, terminal: terminal, finisher: finisher)
        }
    }

    terminal.say(sayThis)
    guard yes(terminal.ask("Has everyone on the call agreed to being recorded? [y/N] ")) else {
        terminal.say("Nothing was recorded.")
        return 0
    }
    let consentAt = now()
    let names = (terminal.ask("Who else is on the call? (names, comma separated, or Enter) ") ?? "")
        .split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }

    let folder: URL
    let lock: FileLock
    var session = Session(started: consentAt, consentAt: consentAt, me: env.me, with: names, notes: env.notes.path)
    do {
        (folder, lock) = try newSession(in: env.work, at: consentAt)
        try session.save(folder)
    } catch {
        terminal.say("brain meet could not start: \(error.localizedDescription)")
        return 1
    }
    defer { withExtendedLifetime(lock) {} }

    let (messages, send) = AsyncStream<Message>.makeStream()
    do {
        try await capture.start(
            you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
            events: { send.yield(.capture($0)) })
    } catch {
        terminal.say("brain meet could not record: \(error.localizedDescription)")
        try? FileManager.default.removeItem(at: folder)
        return 1
    }
    terminal.say("Recording. Enter stops and transcribes. d then Enter stops and deletes.")

    let keys = terminal.keys()
    let listening = Task {
        for await key in keys { send.yield(.key(key)) }
    }
    let ticking = Task {
        while !Task.isCancelled {
            try? await Task.sleep(for: tick)
            send.yield(.tick)
        }
    }
    defer {
        listening.cancel()
        ticking.cancel()
    }

    let began = now()
    var watch = SilenceWatch(start: began.timeIntervalSinceReferenceDate)
    var devices: [Side: String] = [:]
    var peaks: [Side: Float] = [:]
    var everHeard: Set<Side> = []
    var toldFix: Set<Side> = []
    // The stream ending without a key keeps the audio.
    var pressed = Key.keep
    loop: for await message in messages {
        switch message {
        case .capture(.level(let side, let peak)):
            watch.note(side, peak: peak, at: now().timeIntervalSinceReferenceDate)
            peaks[side] = max(peaks[side] ?? 0, peak)
            if heard([peak]) { everHeard.insert(side) }
        case .capture(.started(let side, let offset)):
            if side == .you { session.youOffset = offset } else { session.themOffset = offset }
            try? session.save(folder)
        case .capture(.device(let side, let name)):
            if let before = devices[side], before != name {
                terminal.say("\(side.rawValue): now listening to \(name)")
            }
            devices[side] = name
        case .tick:
            let silent = watch.tick(at: now().timeIntervalSinceReferenceDate)
            // A side that was heard once has its permission; only a side never heard is told to fix one.
            for side in silent where !everHeard.contains(side) && toldFix.insert(side).inserted {
                terminal.say((side == .you ? Permission.microphone : .systemAudio).quiet(holder: permissions.holder))
            }
            terminal.status(statusLine(elapsed: now().timeIntervalSince(began), peaks: peaks, silent: silent, devices: devices))
            peaks = [:]
        case .key(let key):
            pressed = key
            break loop
        }
    }
    await capture.stop()
    terminal.stopListening()

    if pressed == .discard {
        try? FileManager.default.removeItem(at: folder)
        terminal.say("Deleted. Nothing was kept.")
        return 0
    }
    session.ended = now()
    session.unheard = [Side.you, .them].filter { !everHeard.contains($0) }
    try? session.save(folder)
    if pressed == .keep {
        terminal.say("Kept. brain meet retry writes it up.")
        return 0
    }
    return await finish(folder, session, terminal: terminal, finisher: finisher)
}

/// Before anyone is asked anything: the microphone, then system audio. Returns the exit code when the
/// call should not go on.
private func checkPermissions(_ permissions: Permissions, env: Env, terminal: Terminal, now: Date) async -> Int32? {
    // The microphone is asked before anything else, so its question never comes in the middle of the test below.
    var mic = permissions.micStatus()
    if mic == .notDetermined { mic = await permissions.requestMicrophone() }
    if mic != .authorized {
        terminal.say(Permission.microphone.missing(holder: permissions.holder))
        permissions.openPane(.microphone)
        return 1
    }
    let stamp = env.work.deletingLastPathComponent().appendingPathComponent("permissions.json")
    if let last = Stamp.read(stamp), last.build == permissions.build, now.timeIntervalSince(last.heardAt) < 7 * 86400 { return nil }
    let verdict = await permissions.testSystemAudio()
    if verdict == .granted {
        Stamp(build: permissions.build, heardAt: now).write(stamp)
        return nil
    }
    switch verdict {
    case .notHeard:
        terminal.say(Permission.systemAudio.missing(holder: permissions.holder))
        permissions.openPane(.systemAudio)
    case .soundOff:
        terminal.say("Your sound is off, so the check could not run.")
    default:
        terminal.say("The check that the call can be heard could not run.")
    }
    if yes(terminal.ask("Record just your side for now? [y/N] ")) { return nil }
    terminal.say("Nothing was recorded.")
    return 0
}

/// `brain meet retry`: writes up whatever was never written up.
public func retry(env: Env, terminal: Terminal, finisher: Finisher) async -> Int32 {
    let folders = unfinished(in: env.work)
    if folders.isEmpty { terminal.say("Nothing to write up.") }
    var code: Int32 = 0
    for folder in folders {
        code = max(code, await writeUp(folder, terminal: terminal, finisher: finisher))
    }
    return code
}

/// `brain meet drop`: deletes whatever was never written up, once a person says so.
public func drop(env: Env, terminal: Terminal) async -> Int32 {
    guard terminal.interactive else {
        terminal.say("brain meet drop deletes recordings, so run it in a terminal.")
        return 1
    }
    let folders = unfinished(in: env.work)
    let plural = folders.count == 1 ? "" : "s"
    if !folders.isEmpty && !yes(terminal.ask("Delete \(folders.count) unfinished recording\(plural)? [y/N] ")) {
        terminal.say("Nothing was deleted.")
        return 0
    }
    var dropped = 0
    for folder in folders {
        do {
            try FileManager.default.removeItem(at: folder)
            dropped += 1
        } catch {
            terminal.say("Could not delete a recording: \(error.localizedDescription)")
            return 1
        }
    }
    terminal.say("Deleted \(dropped) unfinished recording\(dropped == 1 ? "" : "s").")
    return 0
}

private func writeUp(_ folder: URL, terminal: Terminal, finisher: Finisher) async -> Int32 {
    guard let lock = FileLock(folder) else { return 0 }
    defer { withExtendedLifetime(lock) {} }
    do {
        return await finish(folder, try Session.read(folder), terminal: terminal, finisher: finisher)
    } catch {
        terminal.say("A recording could not be read: \(error.localizedDescription)")
        return 1
    }
}

/// The audio goes only once the note is on disk.
private func finish(_ folder: URL, _ session: Session, terminal: Terminal, finisher: Finisher) async -> Int32 {
    terminal.say("Transcribing...")
    do {
        _ = try await finisher.finish(folder, session)
    } catch {
        terminal.say("brain meet could not write it up: \(error.localizedDescription). The audio is kept; brain meet retry tries again.")
        return 1
    }
    try? FileManager.default.removeItem(at: folder)
    terminal.say("Saved. Open it with: brain meetings open")
    return 0
}

private func yes(_ answer: String?) -> Bool {
    answer == "y" || answer == "Y"
}

private func newSession(in work: URL, at: Date) throws -> (URL, FileLock) {
    let format = DateFormatter()
    format.locale = Locale(identifier: "en_US_POSIX")
    format.dateFormat = "yyyyMMdd-HHmmss"
    var name = format.string(from: at)
    var nth = 1
    while FileManager.default.fileExists(atPath: work.appendingPathComponent(name).path) {
        nth += 1
        name = "\(format.string(from: at))-\(nth)"
    }
    let folder = work.appendingPathComponent(name)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    guard let lock = FileLock(folder) else { throw CocoaError(.fileLocking) }
    return (folder, lock)
}

/// One row of an 80 column window: a silent side shows its device in place of its meter.
func statusLine(elapsed: TimeInterval, peaks: [Side: Float], silent: [Side], devices: [Side: String]) -> String {
    let seconds = Int(elapsed)
    let clock = String(format: "%d:%02d", seconds / 60, seconds % 60)
    let sides = [Side.you, Side.them].map { side in
        if silent.contains(side) {
            return "\(side.rawValue) silent: \((devices[side] ?? "no device").prefix(20))"
        }
        let bars = Int((min(1, Double(peaks[side] ?? 0).squareRoot()) * 8).rounded())
        return "\(side.rawValue) [\(String(repeating: "#", count: bars))\(String(repeating: ".", count: 8 - bars))]"
    }
    return ([clock] + sides).joined(separator: "  ")
}
