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
    /// An answer of the consent source, nil when there is none to decide from, and when it was asked.
    case read(Reading?, sent: Date)
}

private let sayThis = "Say this to them: \"\(consentLine)\""

/// `brain meet`: asks for consent, records until told to stop, and writes the call up. With a
/// consent source it records only while the source says nobody is on a meet call, and keeps only
/// what the source vouched for: a meet call is watch's to record.
public func record(
    env: Env, terminal: Terminal, capture: Capture, finisher: Finisher, source: ConsentSource?, people: People?,
    now: @escaping @Sendable () -> Date, steady: @escaping @Sendable () -> TimeInterval, tick: Duration = .seconds(1),
    poll: Duration = .seconds(Tracker.poll)
) async -> Int32 {
    guard terminal.interactive else {
        terminal.say("brain meet asks for consent, so run it in a terminal.")
        return 1
    }
    // A call the source marks held is written elsewhere, so brain says where.
    guard source == nil || env.held != nil else {
        terminal.say("run this as brain meet")
        return 1
    }
    // A cut is told from one steady clock, so a wall clock stepped during the call moves none.
    let epoch = now().addingTimeInterval(-steady())
    let time: @Sendable () -> Date = { epoch.addingTimeInterval(steady()) }
    // Its lock is held through the questions and the call, so a watch cannot start beside them.
    guard var claimed = await claim(Claim(), env: env, terminal: terminal, source: source, now: now, time: time) else { return 1 }
    defer { withExtendedLifetime(claimed) {} }
    expire(in: env.work, now: now())
    for folder in recoverable(in: env.work) {
        let when = (try? Session.read(folder)).map { $0.started.formatted(date: .abbreviated, time: .shortened) } ?? "an unknown time"
        if yes(terminal.ask("A recording from \(when) was never written up. Transcribe it now? [y/N] ")) {
            // Writing up records nothing and takes a while, so the call is asked about again after it.
            claimed.lock = nil
            _ = await writeUp(folder, terminal: terminal, finisher: finisher)
            guard let again = await claim(claimed, env: env, terminal: terminal, source: source, now: now, time: time) else { return 1 }
            claimed = again
        }
    }

    terminal.say(sayThis)
    guard yes(terminal.ask("Has everyone on the call agreed to being recorded? [y/N] ")) else {
        terminal.say("Nothing was recorded.")
        return 0
    }
    let consentAt = time()
    let names = (terminal.ask("Who else is on the call? (names, comma separated, or Enter) ") ?? "")
        .split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    // brain remembers who asked not to be recorded; a guest named here is asked about before anything starts.
    if let people, !names.isEmpty {
        let seats = names.enumerated().map { Seat(pid: String($0.offset), ok: true, here: true, label: $0.element) }
        switch await people.mayRecord(seats) {
        case .allow: break
        case .deny:
            terminal.say("Not recording: someone on this call asked not to be recorded.")
            return 0
        case .failed:
            terminal.say("Not recording: brain could not check whether someone on this call asked not to be recorded.")
            return 1
        }
    }

    let folder: URL
    let lock: FileLock
    var session = Session(started: consentAt, consentAt: consentAt, me: env.me, with: names, notes: env.notes.path)
    claimed.limit(&session, held: env.held)
    do {
        (folder, lock) = try newSession(in: env.work, at: consentAt)
        try session.save(folder)
    } catch {
        terminal.say("brain meet could not start: \(error.localizedDescription)")
        return 1
    }
    defer { withExtendedLifetime(lock) {} }

    let (messages, send) = AsyncStream<Message>.makeStream()
    let slept: TimeInterval
    do {
        slept = try await capture.start(
            you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
            events: { send.yield(.capture($0)) })
    } catch {
        terminal.say("brain meet could not record: \(error.localizedDescription)")
        try? FileManager.default.removeItem(at: folder)
        return 1
    }
    // Offsets and any cut count from the capture's start, which is now.
    session.started = time()
    try? session.save(folder)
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
    // A run its source limits ends at the first answer it cannot use, so it asks no refused token again.
    let limited = claimed.limited
    let asking = source.map { source in
        Task {
            var turnedDown = TurnedDown()
            while !Task.isCancelled {
                let sent = time()
                let answer = await source.answer()
                send.yield(.read(Tracker.usable(answer, now: now()), sent: sent))
                let shut = !limited && turnedDown.heed(answer, telling: terminal)
                try? await Task.sleep(for: shut ? poll * Int(backOff / Tracker.poll) : poll)
            }
        }
    }
    defer {
        listening.cancel()
        ticking.cancel()
    }

    let began = time()
    var watch = SilenceWatch(start: began.timeIntervalSinceReferenceDate)
    var devices: [Side: String] = [:]
    var peaks: [Side: Float] = [:]
    /// When the last answer was asked for. At first when recording began, less any time the Mac
    /// slept while it was beginning: a slow start is no gap, and a sleep in it is one.
    var asked = session.started - slept
    var warnedAt: [Side: TimeInterval] = [:]
    // A side heard on its device has its permission; a pause after that is not worth the log.
    var heardOn: Set<Side> = []
    var heardEver: Set<Side> = []
    // The stream ending without a key keeps the audio.
    var pressed = Key.keep
    /// Why the consent source ended the run, when it did.
    var ended: String?
    loop: for await message in messages {
        switch message {
        case .capture(.level(let side, let peak)):
            watch.note(side, peak: peak, at: time().timeIntervalSinceReferenceDate)
            if heard([peak]) {
                heardOn.insert(side)
                heardEver.insert(side)
            }
            peaks[side] = max(peaks[side] ?? 0, peak)
        case .capture(.started(let side, let offset)):
            if side == .you { session.youOffset = offset } else { session.themOffset = offset }
            try? session.save(folder)
        case .capture(.device(let side, let name)):
            if let before = devices[side], before != name {
                terminal.say("\(side.rawValue): now listening to \(name)")
                watch.restart(side, at: time().timeIntervalSinceReferenceDate)
                heardOn.remove(side)
                warnedAt[side] = nil
            }
            devices[side] = name
        case .tick:
            let at = time().timeIntervalSinceReferenceDate
            let silent = watch.tick(at: at)
            for side in [Side.you, Side.them] where silent.contains(side) && !heardOn.contains(side) {
                if let last = warnedAt[side], at - last < silenceReminder { continue }
                warnedAt[side] = at
                terminal.say(silenceWarning(side, device: devices[side], heardBefore: heardEver.contains(side)))
            }
            terminal.status(statusLine(elapsed: time().timeIntervalSince(began), peaks: peaks, silent: silent, devices: devices))
            peaks = [:]
        case .key(let key):
            pressed = key
            break loop
        case .read(let read, let sent):
            let step = claimed.follow(read, sent: sent, after: asked)
            asked = sent
            // A meet call ends any run, one that went on without the source too, and limits it. A run
            // already limited ends with whatever else would end a watched call: an answer missing or
            // late.
            if let read, read.why != .noneLive {
                ended = "a meet call is on"
                claimed.limited = true
            } else if step != .keep && claimed.limited {
                ended = "the consent check could not be reached"
            }
            claimed.limit(&session, held: env.held)
            if claimed.limited && (try? session.save(folder)) == nil { ended = ended ?? "the recording could not be saved" }
            if ended != nil { break loop }
        }
    }
    // Nothing more is asked once nothing more is recorded.
    asking?.cancel()
    // How far the run may be kept is on disk before anything is waited for, so a kill from here on
    // finds it. Without it nothing can say how much may be written up.
    session.ended = time()
    session.unheard = [Side.you, .them].filter { !heardEver.contains($0) }
    let unsaved = (try? session.save(folder)) == nil && session.keepUntil != nil
    if unsaved { try? FileManager.default.removeItem(at: folder) }
    await capture.stop()
    terminal.stopListening()
    if let ended { terminal.say("Stopped: \(ended). Only what came before is kept.") }

    if pressed == .discard {
        try? FileManager.default.removeItem(at: folder)
        terminal.say("Deleted. Nothing was kept.")
        return 0
    }
    let kept = !unsaved && settle(folder)
    // Whoever records next waits until this one is cut.
    claimed.lock = nil
    guard kept else {
        let why =
            unsaved
            ? "the recording could not be saved"
            : ended.map { "\($0) and the recording could not be cut to before it" }
                ?? "the consent check vouched for none of the recording"
        terminal.say(
            FileManager.default.fileExists(atPath: folder.path)
                ? "Not written up: \(why), and it could not be deleted. brain meet drop deletes it."
                : "Nothing was kept: \(why).")
        return 0
    }
    if ended == nil && pressed == .keep {
        terminal.say("Kept. brain meet retry writes it up.")
        return 0
    }
    return await writeUp(folder, terminal: terminal, finisher: finisher, lock: lock)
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

/// `lock` is the folder's, for a caller that has it already.
func writeUp(_ folder: URL, terminal: Terminal, finisher: Finisher, lock: FileLock? = nil) async -> Int32 {
    guard let lock = lock ?? FileLock(folder) else { return 0 }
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

/// Leave for a run started by hand to record, and what its source has said of it.
private struct Claim {
    /// The recording lock, while the run needs it.
    var lock: FileLock?
    /// What the source has vouched for of the run: that nobody is on a meet call.
    var heard = Watched(room: nil, cleanUntil: .distantPast)
    /// The run is kept only as far as that.
    var limited = false

    /// Follows the run by one answer, asked after the one at `last`, as a watched call is followed.
    /// No people are asked and silence ends nothing: nobody is on a meet call while it goes on.
    mutating func follow(_ read: Reading?, sent: Date, after last: Date) -> Step {
        heard.follow(read, sent: sent, after: last, over: false, hearing: true, people: .allow)
    }

    /// Puts the run's limit in its session, when it has one. `held` is there whenever a source is.
    func limit(_ session: inout Session, held: URL?) {
        if limited, let held { session.vouch(heard, held: held) }
    }
}

/// The recording lock, if a run started by hand may go on: with a source, only while nobody is on a
/// meet call. What `earlier` heard of the run is carried on.
private func claim(
    _ earlier: Claim, env: Env, terminal: Terminal, source: ConsentSource?, now: @Sendable () -> Date, time: @Sendable () -> Date
) async -> Claim? {
    guard let lock = recordingLock(in: env.work) else {
        terminal.say("A call is already being recorded on this computer, so this does not start.")
        return nil
    }
    var claim = Claim(lock: lock, heard: earlier.heard)
    guard let source else { return claim }
    let sent = time()
    if let read = Tracker.usable(await source.answer(), now: now()) {
        take(read, sent: sent, fromSessionsLeftIn: env)
        // The run's first answer comes after none.
        _ = claim.follow(read, sent: sent, after: sent)
        if read.why == .noneLive {
            claim.limited = true
            return claim
        }
        terminal.say(read.clean ? "Not recording: a meet call is on, and only brain meet watch records one." : "Not recording: a guest asked.")
    } else {
        // Only a clear no says this call is not the source's to decide.
        let answer = terminal.ask("Is this call on the consent source? [y/n] ")
        if answer == "n" || answer == "N" { return claim }
        terminal.say("Not recording: the consent check could not be reached.")
    }
    return nil
}

/// What a read says against a call a watch left is taken from it, and cut, before it can be written
/// up.
private func take(_ read: Reading, sent: Date, fromSessionsLeftIn env: Env) {
    guard let held = env.held else { return }
    for folder in unfinished(in: env.work) {
        guard let lock = FileLock(folder), var session = try? Session.read(folder) else { continue }
        if withdraw(read, sent: sent, from: &session, in: folder, held: held) { _ = settle(folder) }
        withExtendedLifetime(lock) {}
    }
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
