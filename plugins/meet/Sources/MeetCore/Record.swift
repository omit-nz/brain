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

/// How long a side may say nothing before it is called silent.
let silenceAfter: TimeInterval = 15

/// Notices a side that has had nothing to say for `silenceAfter`.
public struct SilenceWatch {
    private var lastHeard: [Side: TimeInterval]

    public init(start: TimeInterval) {
        lastHeard = [.you: start, .them: start]
    }

    public mutating func note(_ side: Side, peak: Float, at: TimeInterval) {
        if heard([peak]) { lastHeard[side] = at }
    }

    /// A new device starts its own 15 seconds.
    public mutating func restart(_ side: Side, at: TimeInterval) {
        lastHeard[side] = at
    }

    public func tick(at: TimeInterval) -> [Side] {
        [Side.you, Side.them].filter { at - (lastHeard[$0] ?? at) >= silenceAfter }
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
    env: Env, terminal: Terminal, capture: Capture, finisher: Finisher,
    now: @escaping @Sendable () -> Date, tick: Duration = .seconds(1)
) async -> Int32 {
    expire(env, now: now(), terminal: terminal)
    guard terminal.interactive else {
        terminal.say("brain meet asks for consent, so run it in a terminal.")
        return 1
    }
    guard keepOutOfBackups(env.work, terminal: terminal) else { return 1 }
    for folder in unfinished(in: env.work) {
        if yes(terminal.ask("A recording from \(when(folder)) was never written up. Transcribe it now? [y/N] ")) {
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
    var warnedAt: [Side: TimeInterval] = [:]
    // A side heard on its device has its permission; a pause after that is not worth the log.
    var heardOn: Set<Side> = []
    var heardEver: Set<Side> = []
    var garbled: Set<Side> = []
    // The stream ending without a key keeps the audio.
    var pressed = Key.keep
    loop: for await message in messages {
        switch message {
        case .capture(.level(let side, let peak)):
            watch.note(side, peak: peak, at: now().timeIntervalSinceReferenceDate)
            if heard([peak]) {
                heardOn.insert(side)
                heardEver.insert(side)
            }
            peaks[side] = max(peaks[side] ?? 0, peak)
        case .capture(.garbled(let side, let wrong)):
            if !wrong {
                garbled.remove(side)
                watch.restart(side, at: now().timeIntervalSinceReferenceDate)
            } else if garbled.insert(side).inserted {
                terminal.say(garbledWarning)
            }
        case .capture(.started(let side, let offset)):
            if side == .you { session.youOffset = offset } else { session.themOffset = offset }
            try? session.save(folder)
        case .capture(.device(let side, let name)):
            if let before = devices[side], before != name {
                terminal.say("\(side.rawValue): now listening to \(name)")
                watch.restart(side, at: now().timeIntervalSinceReferenceDate)
                heardOn.remove(side)
                warnedAt[side] = nil
            }
            devices[side] = name
        case .tick:
            let at = now().timeIntervalSinceReferenceDate
            let silent = watch.tick(at: at)
            for side in [Side.you, Side.them] where silent.contains(side) && !heardOn.contains(side) && !garbled.contains(side) {
                if let last = warnedAt[side], at - last < silenceReminder { continue }
                warnedAt[side] = at
                terminal.say(silenceWarning(side, device: devices[side], heardBefore: heardEver.contains(side)))
            }
            terminal.status(statusLine(elapsed: now().timeIntervalSince(began), peaks: peaks, silent: silent, devices: devices, garbled: garbled))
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
    session.unheard = [Side.you, .them].filter { !heardEver.contains($0) }
    try? session.save(folder)
    if pressed == .keep {
        terminal.say("Kept. brain meet retry writes it up.")
        return 0
    }
    return await finish(folder, session, terminal: terminal, finisher: finisher)
}

/// `brain meet retry`: writes up whatever was never written up, then asks about each call that was.
public func retry(env: Env, terminal: Terminal, finisher: Finisher) async -> Int32 {
    guard keepOutOfBackups(env.work, terminal: terminal) else { return 1 }
    let left = unfinished(in: env.work)
    let written = recordings(in: env.work).filter { !left.contains($0) }
    if left.isEmpty && written.isEmpty { terminal.say("Nothing to write up.") }
    var code: Int32 = 0
    for folder in left {
        code = max(code, await writeUp(folder, terminal: terminal, finisher: finisher))
    }
    for folder in written
    where yes(terminal.ask("The call from \(when(folder)) is already written up. Write it again, as a second note? [y/N] ")) {
        code = max(code, await writeUp(folder, terminal: terminal, finisher: finisher))
    }
    return code
}

/// `brain meet drop`: deletes every recording still on disk, once a person says so.
public func drop(env: Env, terminal: Terminal) async -> Int32 {
    guard terminal.interactive else {
        terminal.say("brain meet drop deletes recordings, so run it in a terminal.")
        return 1
    }
    let folders = recordings(in: env.work)
    let plural = folders.count == 1 ? "" : "s"
    let left = unfinished(in: env.work).count
    let never = left == 0 ? "" : ", \(left) never written up"
    if !folders.isEmpty && !yes(terminal.ask("Delete \(folders.count) recording\(plural)\(never)? [y/N] ")) {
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
    terminal.say("Deleted \(dropped) recording\(dropped == 1 ? "" : "s").")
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

/// The audio stays, so the person can check the note against it.
private func finish(_ folder: URL, _ session: Session, terminal: Terminal, finisher: Finisher) async -> Int32 {
    terminal.say("Transcribing...")
    do {
        _ = try await finisher.finish(folder, session)
    } catch {
        terminal.say("brain meet could not write it up: \(error.localizedDescription). The audio is kept; brain meet retry tries again.")
        return 1
    }
    terminal.say("Saved. Open it with: brain meetings open")
    terminal.say(soundKept)
    // A call being written again is marked already.
    if session.writtenUp == true { return 0 }
    var written = session
    written.writtenUp = true
    do {
        try written.save(folder)
    } catch {
        terminal.say("The note is saved, but brain meet could not mark the call as written up: \(error.localizedDescription). A later run may offer it as never written up, and writing it up again makes a second note.")
        return 1
    }
    return 0
}

/// The words said about the sound hold only while no backup takes a copy of it. The mark is on the
/// folder, so what is written in it later is covered too.
private func keepOutOfBackups(_ work: URL, terminal: Terminal) -> Bool {
    var folder = work
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    do {
        try folder.setResourceValues(values)
        return true
    } catch {
        terminal.say("brain meet could not keep recordings out of backups: \(error.localizedDescription)")
        return false
    }
}

private let soundKept =
    "The sound is kept on this computer so you can check the note. brain meet retry writes the note again. brain meet drop deletes the sound. After seven days, the next brain meet run deletes it. Until you run brain meet again, it stays."

private func when(_ folder: URL) -> String {
    (try? Session.read(folder)).map { $0.started.formatted(date: .abbreviated, time: .shortened) } ?? "an unknown time"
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

/// The only side watched for this is the other one. Changing the output restarts it.
let garbledWarning =
    "The other side is not being recorded properly. Switch the Mac's sound output and input to its own speakers and microphone."

/// How often a side that stays silent is warned about again.
let silenceReminder: TimeInterval = 60

/// Where a terminal is allowed to hear each side.
let permissionHint = "System Settings, Privacy & Security, Microphone, and Screen & System Audio Recording"

/// A side never heard on its device goes into the log, not only the status row that the next tick
/// rewrites: a terminal without Microphone permission records silence and says nothing else. A side
/// heard on an earlier device has the permission, so its new device is muted or off.
func silenceWarning(_ side: Side, device: String?, heardBefore: Bool) -> String {
    let named = device.map { " (\($0))" } ?? ""
    let advice = heardBefore
        ? "This side was heard on its last device, so if this is not a quiet moment, check this one is on and not muted."
        : "If this is not a quiet moment, this terminal may lack a permission: \(permissionHint)."
    return "\(side.rawValue): nothing heard yet\(named). \(advice) Fix it before you rely on this recording."
}

/// One row of an 80 column window: a silent side shows its device in place of its meter.
func statusLine(
    elapsed: TimeInterval, peaks: [Side: Float], silent: [Side], devices: [Side: String], garbled: Set<Side> = []
) -> String {
    let seconds = Int(elapsed)
    let clock = String(format: "%d:%02d", seconds / 60, seconds % 60)
    let sides = [Side.you, Side.them].map { side in
        if garbled.contains(side) { return "\(side.rawValue) NOT RECORDED" }
        if silent.contains(side) {
            return "\(side.rawValue) silent: \(cut(devices[side] ?? "no device", columns: 20))"
        }
        let bars = Int((min(1, Double(peaks[side] ?? 0).squareRoot()) * 8).rounded())
        return "\(side.rawValue) [\(String(repeating: "#", count: bars))\(String(repeating: ".", count: 8 - bars))]"
    }
    return ([clock] + sides).joined(separator: "  ")
}
