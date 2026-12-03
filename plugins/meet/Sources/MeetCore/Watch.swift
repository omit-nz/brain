import Foundation

public enum SourceError: LocalizedError, Equatable {
    case unset, notHTTPS, relativeTokenFile

    public var errorDescription: String? {
        switch self {
        case .unset: "meetings.watch is not configured"
        case .notHTTPS: "meetings.watch.url must be an https address"
        case .relativeTokenFile: "meetings.watch.token_file must be a full path"
        }
    }
}

/// The consent source config names: an https address, and the file its token is read from for every
/// request.
public func source(_ env: Env, transport: (URL) -> Transport) throws -> ConsentClient {
    guard let address = env.watchURL, let named = env.tokenFile else { throw SourceError.unset }
    guard let base = URL(string: address), base.scheme == "https", base.host()?.isEmpty == false else { throw SourceError.notHTTPS }
    let file = (named as NSString).expandingTildeInPath
    guard file.hasPrefix("/") else { throw SourceError.relativeTokenFile }
    return ConsentClient(transport: transport(base)) {
        let token = (try? String(contentsOfFile: file, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if token.isEmpty { throw ConsentError.noToken }
        return token
    }
}

/// The consent source config names, or nil when it names none. One that is named and cannot be used
/// is an error: it is never taken for none.
public func configuredSource(_ env: Env, transport: (URL) -> Transport) throws -> ConsentClient? {
    do {
        return try source(env, transport: transport)
    } catch SourceError.unset {
        return nil
    }
}

/// What `brain stop`, and a watch that config turns off, ask for: no watch may start again, so what
/// the last one left is cut back now, as a start would. Nothing is asked or written up. Fails when
/// something of it could not be seen to.
public func settleLeft(in work: URL, terminal: Terminal, patience: Duration = .seconds(5)) async -> Int32 {
    // The watch just stopped may not have gone yet, and its locks say so.
    let clock = ContinuousClock()
    let deadline = clock.now + patience
    while meetCallHeld(in: work) && clock.now < deadline { try? await Task.sleep(for: .milliseconds(50)) }
    var tracker = Tracker(work)
    tracker.stopLeft(in: work)
    _ = recoverable(in: work)
    do {
        try tracker.save(work)
    } catch {
        terminal.say(stoppedUnsaved)
        return 1
    }
    return meetCallHeld(in: work) ? 1 : 0
}

private let stoppedUnsaved = "The stopped rooms could not be saved, so a restart may record a stopped call again."

private enum Beat: Sendable {
    case tick
    case capture(CaptureEvent)
    /// The call that just ended is cut back and handed on, once its last events are in.
    case wrap
}

let backOff: TimeInterval = 30
private let heartbeat: TimeInterval = 15
/// A call with nothing to hear on either side this long after it began is not a call.
private let patience: TimeInterval = 30

/// `brain meet watch`: records a call only while the consent source vouches for every guest, and
/// writes it up with no question. Nothing is typed at it: a signal ends it, and the next start
/// finishes what it was recording, as after a crash.
public func watch(
    env: Env, terminal: Terminal, capture: Capture, finisher: Finisher, source: ConsentSource, people: People?,
    now: @escaping @Sendable () -> Date, steady: @escaping @Sendable () -> TimeInterval, tick: Duration = .milliseconds(500),
    pause: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
) async -> Int32 {
    guard let held = env.held else {
        terminal.say("run this as brain meet watch")
        return 1
    }
    // One watch at a time: a second would record again what the first has stopped.
    guard let watching = watchingLock(in: env.work) else {
        terminal.say("brain meet watch is already running on this computer.")
        return 1
    }
    defer { withExtendedLifetime(watching) {} }
    let (beats, send) = AsyncStream<Beat>.makeStream()
    var watcher = Watcher(
        env: env, held: held, terminal: terminal, capture: capture, finisher: finisher, source: source,
        people: people, now: now, steady: steady, send: send, tracker: Tracker(env.work))
    watcher.cutBack()

    send.yield(.tick)
    for await beat in beats {
        switch beat {
        case .tick:
            await watcher.tick()
            // The next one is asked for only once this one is dealt with.
            Task {
                await pause(tick)
                send.yield(.tick)
            }
        case .capture(let event): await watcher.take(event)
        case .wrap: watcher.wrap()
        }
    }
    return 0
}

/// The call being recorded. Dropping it lets go of its session and of the recording lock.
private struct Call {
    let folder: URL
    let lock: FileLock
    let recording: FileLock
    var session: Session
    var heard = false
}

/// A session a killed watch left, locked while a read may still be about its call.
private struct Left {
    let folder: URL
    let lock: FileLock
    let room: String
    /// How far its call was vouched for, which no later read moves.
    let vouched: Date
    var session: Session
}

/// What meet is told of the recorder.
private struct Told: Equatable {
    var room: String?
    var state = State.idle
    var reason: Reason?
    var kept: Kept?
}

private struct Watcher {
    let env: Env
    let held: URL
    let terminal: Terminal
    let capture: Capture
    let finisher: Finisher
    let source: ConsentSource
    let people: People?
    let now: @Sendable () -> Date
    /// Seconds that pass, whatever the wall clock is set to.
    let steady: @Sendable () -> TimeInterval
    let send: AsyncStream<Beat>.Continuation
    var tracker: Tracker

    private var call: Call?
    private var next = -TimeInterval.infinity
    /// What the wall clock read at zero on the steady one, as of the last poll with no call. A call's
    /// times are all told from it, so a wall clock stepped during the call moves no cut.
    private var epoch = Date.distantPast
    /// The token was turned down at the last poll.
    private var shut = false
    private var turnedDown = TurnedDown()
    private var unrecovered = true
    private var left: [Left] = []
    /// What the heartbeat repeats: the recording, or nothing.
    private var standing = Told()
    private var saidAt = -TimeInterval.infinity
    /// The stopped rooms could not be saved at the last try, and that has been said.
    private var unsaved = false
    /// The call last turned away, which is said once.
    private var turnedAway: Told?
    private var declines: Set<String> = []
    private var posts: Task<Void, Never>?
    private var telling: Task<Void, Never>?
    private var writing: Task<Void, Never>?

    init(
        env: Env, held: URL, terminal: Terminal, capture: Capture, finisher: Finisher, source: ConsentSource,
        people: People?, now: @escaping @Sendable () -> Date, steady: @escaping @Sendable () -> TimeInterval,
        send: AsyncStream<Beat>.Continuation, tracker: Tracker
    ) {
        self.env = env
        self.held = held
        self.terminal = terminal
        self.capture = capture
        self.finisher = finisher
        self.source = source
        self.people = people
        self.now = now
        self.steady = steady
        self.send = send
        self.tracker = tracker
    }

    private func time() -> Date {
        epoch.addingTimeInterval(steady())
    }

    mutating func tick() async {
        if steady() >= next {
            // A watch stays up for weeks, so old audio is expired as it goes.
            expire(in: env.work, now: now())
            await ask()
        }
        if !shut && steady() - saidAt >= heartbeat { tell(standing) }
    }

    private mutating func ask() async {
        if call == nil { epoch = now().addingTimeInterval(-steady()) }
        let (asked, sent) = (steady(), time())
        let read = await source.answer()
        // When the read arrived, which is the one moment it is judged at.
        let taken = now()
        shut = turnedDown.heed(read, telling: terminal)
        next = asked + (shut ? backOff : Tracker.poll)

        let usable = Tracker.usable(read, now: taken)
        var verdict = Verdict.allow
        if let usable {
            // Two live calls name no guest, so they say nothing of a call that was left.
            if unrecovered && usable.why != .multiple { recover() }
            heed(usable, forLeft: sent)
            pass(on: usable)
            if usable.clean, let people {
                // What the read says of who is on the call is on disk before brain is waited for.
                tracker.heed(usable, sent: sent)
                _ = persist()
                verdict = await people.mayRecord(usable.guests)
            }
        }
        let hearing = call.map { $0.heard || time().timeIntervalSince($0.session.started) < patience } ?? true
        let step = tracker.step(read: read, sent: sent, now: taken, hearing: hearing, people: verdict)
        if tracker.over { turnedAway = nil }
        release(usable)
        switch step {
        case .idle: remember()
        case .refuse(let room, let stop): turnAway(room, stop)
        case .start(let room): await begin(room)
        case .keep: if !persist() { await abandon() }
        case .end: await end()
        }
    }

    /// Saves the stopped rooms between calls, and says once when that fails.
    private mutating func remember() {
        do {
            try tracker.save(env.work)
            unsaved = false
        } catch {
            if !unsaved { terminal.say(stoppedUnsaved) }
            unsaved = true
        }
    }

    /// What a killed watch left is cut back before anything is waited for, so declined audio never
    /// waits on disk for a read.
    mutating func cutBack() {
        tracker.stopLeft(in: env.work)
        _ = recoverable(in: env.work) { report($0, settled: false) }
    }

    /// Takes the sessions a killed watch left, at the first read that can be used.
    private mutating func recover() {
        unrecovered = false
        left = unfinished(in: env.work).compactMap { folder in
            guard let lock = FileLock(folder), let session = try? Session.read(folder), let watched = session.watched, let room = watched.room
            else { return nil }
            return Left(folder: folder, lock: lock, room: room, vouched: watched.cleanUntil, session: session)
        }
    }

    /// What a read says against a call that was left is cut from it at once. A no that reaches into
    /// it ends the room's call.
    private mutating func heed(_ read: Reading, forLeft sent: Date) {
        var still: [Left] = []
        for var one in left {
            let saved = withdraw(read, sent: sent, from: &one.session, in: one.folder, held: held)
            if one.session.watched?.stop != nil { tracker.declined(one.room, vouched: one.vouched, now: now()) }
            if saved && settle(one.folder) { still.append(one) } else { report(one.session, settled: false) }
        }
        left = still
    }

    /// A call that was left is written up once no read can add to it: its room is over or stopped,
    /// another is live, or its room's name no longer means it.
    private mutating func release(_ read: Reading?) {
        var still: [Left] = []
        for one in left {
            if tracker.over || tracker.isStopped(one.room) || (read?.room ?? one.room) != one.room || Tracker.isPast(one.vouched, now: now()) {
                handOn(one.folder, one.session, one.lock)
            } else {
                still.append(one)
            }
        }
        left = still
    }

    /// brain hears of each guest's no once for a call.
    private mutating func pass(on read: Reading) {
        guard let people, let room = read.room else { return }
        for seat in read.guests where seat.here && !seat.ok {
            guard let name = seat.label, declines.insert("\(room) \(seat.pid)").inserted else { continue }
            let (before, terminal) = (telling, terminal)
            telling = Task {
                await before?.value
                if !(await people.noteDecline(room: room, name: name)) {
                    terminal.say("brain could not be told that a guest asked not to be recorded.")
                }
            }
        }
    }

    private mutating func turnAway(_ room: String?, _ stop: Stop) {
        let away = Told(room: room, state: .stopped, reason: Reason(stop), kept: Kept.none)
        // While a call is being recorded by hand there is nothing here to say about it.
        guard away != turnedAway, !recordingHeld(in: env.work) else { return }
        turnedAway = away
        tell(away)
    }

    private mutating func begin(_ room: String) async {
        guard let recording = recordingLock(in: env.work) else { return tracker.forget() }
        turnedAway = nil
        do {
            let (folder, lock) = try newSession(in: env.work, at: now())
            let session = Session(started: time(), consentAt: time(), me: env.me, with: [], notes: env.notes.path)
            call = Call(folder: folder, lock: lock, recording: recording, session: session)
            // What it vouched for is on disk before there is any audio.
            guard persist() else { throw CocoaError(.fileWriteUnknown) }
            let send = send
            let slept = try await capture.start(
                you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
                events: { send.yield(.capture($0)) })
            // Offsets count from the capture's start, which is now.
            let started = time()
            call?.session.started = started
            tracker.recording(since: started - slept)
            guard persist() else { throw CocoaError(.fileWriteUnknown) }
            standing = Told(room: room, state: .recording)
            tell(standing)
        } catch {
            terminal.say("brain meet could not record: \(error.localizedDescription)")
            await abandon()
        }
    }

    /// What the call has vouched for goes to disk before another second of it counts. False when it
    /// could not.
    private mutating func persist() -> Bool {
        guard var call, let watched = tracker.watched else { return false }
        call.session.vouch(watched, held: held)
        self.call = call
        do {
            try call.session.save(call.folder)
            try tracker.save(env.work)
            return true
        } catch {
            return false
        }
    }

    /// A call that cannot be recorded, or whose history cannot be kept: nothing of it stays, and its
    /// room is not tried again. Meet hears it as no sound: to the host, a recorder that cannot
    /// record has none.
    private mutating func abandon() async {
        guard let room = tracker.watched?.room else { return }
        tracker.stop(room, at: now())
        try? tracker.save(env.work)
        // Off the disk before anything is waited for, so a kill leaves nothing of it.
        if let folder = call?.folder { try? FileManager.default.removeItem(at: folder) }
        await capture.stop()
        call = nil
        standing = Told()
        tell(Told(room: room, state: .stopped, reason: .no_sound, kept: Kept.none))
    }

    private mutating func end() async {
        guard persist() else { return await abandon() }
        standing = Told()
        await capture.stop()
        send.yield(.wrap)
    }

    mutating func take(_ event: CaptureEvent) async {
        switch event {
        case .level(_, let peak):
            if MeetCore.heard([peak]) { call?.heard = true }
        case .started(let side, let offset):
            if side == .you { call?.session.youOffset = offset } else { call?.session.themOffset = offset }
            if call != nil && !persist() { await abandon() }
        case .device:
            break
        }
    }

    /// Cut first, then said, then written up.
    mutating func wrap() {
        guard let call else { return }
        self.call = nil
        // Whoever records next waits until this one is cut.
        defer { withExtendedLifetime(call.recording) {} }
        handOn(call.folder, call.session, call.lock)
    }

    private mutating func handOn(_ folder: URL, _ session: Session, _ lock: FileLock) {
        let settled = settle(folder)
        report(session, settled: settled)
        if settled { writeUpLater(folder, lock) }
    }

    private mutating func report(_ session: Session, settled: Bool) {
        guard let watched = session.meetCall else { return }
        let kept = settled ? Kept(keepUntil: watched.keepUntil, started: session.started, stop: watched.stop) : Kept.none
        tell(Told(room: watched.room, state: .stopped, reason: Reason(watched.stop), kept: kept))
    }

    /// The session stays locked while it waits its turn, so nothing takes it for abandoned.
    private mutating func writeUpLater(_ folder: URL, _ lock: FileLock) {
        let (before, terminal, finisher) = (writing, terminal, finisher)
        writing = Task {
            await before?.value
            _ = await writeUp(folder, terminal: terminal, finisher: finisher, lock: lock)
        }
    }

    /// Posts go one at a time and are never waited for, so a slow one cannot widen the gap between
    /// polls.
    private mutating func tell(_ told: Told) {
        saidAt = steady()
        let (before, source) = (posts, source)
        posts = Task {
            await before?.value
            await source.post(room: told.room, state: told.state, reason: told.reason, kept: told.kept)
        }
    }

}

/// A token that no sooner poll will mend is said once, until a read gets through.
struct TurnedDown {
    private var said = false

    /// Whether `read` was turned down for its token.
    mutating func heed(_ read: Result<Reading, Error>, telling terminal: Terminal) -> Bool {
        guard case .failure(let error) = read else {
            said = false
            return false
        }
        let line: String
        switch error as? ConsentError {
        case .status(401): line = "The consent source refused the token."
        case .noToken: line = "There is no token in the file meetings.watch names."
        default: return false
        }
        if !said { terminal.say("\(line) Trying again every \(Int(backOff)) seconds.") }
        said = true
        return true
    }
}
