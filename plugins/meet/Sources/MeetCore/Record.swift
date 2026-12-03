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

/// `brain meet`: asks for consent, records until told to stop, and writes the call up.
public func record(
    env: Env, terminal: Terminal, capture: Capture, finisher: Finisher, source: ConsentSource?,
    now: @escaping @Sendable () -> Date, tick: Duration = .seconds(1)
) async -> Int32 {
    guard terminal.interactive else {
        terminal.say("brain meet asks for consent, so run it in a terminal.")
        return 1
    }
    // Held through the questions and the call, so a watch cannot start beside them.
    var recording: FileLock?
    var heard: Reading?
    if let claimed = await claim(env: env, terminal: terminal, source: source, now: now) {
        (recording, heard) = claimed
    } else {
        return 1
    }
    defer { withExtendedLifetime(recording) {} }
    // What the read says against a call a watch left is taken from it before it can be written up.
    if let read = heard, let held = env.held {
        for folder in unfinished(in: env.work) {
            guard let lock = FileLock(folder), var session = try? Session.read(folder) else { continue }
            withdraw(read, from: &session, in: folder, held: held)
            withExtendedLifetime(lock) {}
        }
    }
    expire(in: env.work, now: now())
    for folder in recoverable(in: env.work) {
        let when = (try? Session.read(folder)).map { $0.started.formatted(date: .abbreviated, time: .shortened) } ?? "an unknown time"
        if yes(terminal.ask("A recording from \(when) was never written up. Transcribe it now? [y/N] ")) {
            // Writing up records nothing and takes a while, so the call is asked about again after it.
            recording = nil
            _ = await writeUp(folder, terminal: terminal, finisher: finisher)
            recording = await claim(env: env, terminal: terminal, source: source, now: now)?.lock
            if recording == nil { return 1 }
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
    // The stream ending without a key keeps the audio.
    var pressed = Key.keep
    loop: for await message in messages {
        switch message {
        case .capture(.level(let side, let peak)):
            watch.note(side, peak: peak, at: now().timeIntervalSinceReferenceDate)
            peaks[side] = max(peaks[side] ?? 0, peak)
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
            terminal.status(statusLine(elapsed: now().timeIntervalSince(began), peaks: peaks, silent: silent, devices: devices))
            peaks = [:]
        case .key(let key):
            pressed = key
            break loop
        }
    }
    await capture.stop()
    terminal.stopListening()
    recording = nil

    if pressed == .discard {
        try? FileManager.default.removeItem(at: folder)
        terminal.say("Deleted. Nothing was kept.")
        return 0
    }
    session.ended = now()
    try? session.save(folder)
    if pressed == .keep {
        terminal.say("Kept. brain meet retry writes it up.")
        return 0
    }
    return await finish(folder, session, terminal: terminal, finisher: finisher)
}

/// `brain meet retry`: writes up whatever was never written up.
public func retry(env: Env, terminal: Terminal, finisher: Finisher) async -> Int32 {
    let folders = recoverable(in: env.work)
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

/// `held` is the lock on the folder, for a caller that has it already.
func writeUp(_ folder: URL, terminal: Terminal, finisher: Finisher, held: FileLock? = nil) async -> Int32 {
    guard let lock = held ?? FileLock(folder) else { return 0 }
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

/// The recording lock, and the source's read when it gave one, if a run started by hand may go on.
/// Such a run answers for the whole call, so a guest's no refuses it before anything is asked.
private func claim(
    env: Env, terminal: Terminal, source: ConsentSource?, now: @Sendable () -> Date
) async -> (lock: FileLock, read: Reading?)? {
    guard let lock = recordingLock(in: env.work) else {
        terminal.say("A call is already being recorded on this computer, so this does not start.")
        return nil
    }
    guard let source else { return (lock, nil) }
    if let read = Tracker.usable(await source.answer(), now: now()) {
        if read.clean || read.why == .noneLive { return (lock, read) }
        terminal.say("Not recording: a guest asked.")
    } else {
        // Only a clear no says this call is not the source's to decide.
        let answer = terminal.ask("Is this call on the consent source? [y/n] ")
        if answer == "n" || answer == "N" { return (lock, nil) }
        terminal.say("Not recording: the consent check could not be reached.")
    }
    return nil
}

func newSession(in work: URL, at: Date) throws -> (URL, FileLock) {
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
