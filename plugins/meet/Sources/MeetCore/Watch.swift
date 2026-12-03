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

/// The terminal of a watch: what it says goes to its log. It asks nothing and nothing is typed at
/// it. A signal ends the process, and the next start finishes what it was recording, as after a
/// crash.
public struct WatchTerminal: Terminal {
    public init() {}
    public var interactive: Bool { false }
    public func say(_ line: String) {
        print(line)
        fflush(stdout)
    }
    public func ask(_ prompt: String) -> String? { nil }
    public func status(_ line: String) {}
    public func keys() -> AsyncStream<Key> { AsyncStream { _ in } }
    public func stopListening() {}
}

private enum Beat: Sendable {
    case tick
    case capture(CaptureEvent)
    /// The call that just ended is cut back and handed on, once its last events are in.
    case wrap
    case quit
}

private let poll: TimeInterval = 2
private let backOff: TimeInterval = 30
private let heartbeat: TimeInterval = 15
/// A call with nothing to hear on either side this long after it began is not a call.
private let patience: TimeInterval = 30

/// `brain meet watch`: records a call only while the consent source vouches for every guest, and
/// writes it up with no question.
public func watch(
    env: Env, terminal: Terminal, capture: Capture, finisher: Finisher, source: ConsentSource, people: People?,
    now: @escaping @Sendable () -> Date, tick: Duration = .milliseconds(500),
    pause: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
) async -> Int32 {
    guard let held = env.held else {
        terminal.say("run this as brain meet watch")
        return 1
    }
    let (beats, send) = AsyncStream<Beat>.makeStream()
    let keys = terminal.keys()
    let listening = Task {
        for await _ in keys { send.yield(.quit) }
    }
    defer { listening.cancel() }
    expire(in: env.work, now: now())
    var watcher = Watcher(
        env: env, held: held, terminal: terminal, capture: capture, finisher: finisher, source: source,
        people: people, now: now, send: send, tracker: Tracker(env.work))
    watcher.cutBack()

    send.yield(.tick)
    loop: for await beat in beats {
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
        case .quit: break loop
        }
    }
    await watcher.quit()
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
    let send: AsyncStream<Beat>.Continuation
    var tracker: Tracker

    private var call: Call?
    private var next = Date.distantPast
    /// The token was turned down at the last poll, and whether that has been said.
    private var shut = false
    private var saidShut = false
    private var unrecovered = true
    /// What the heartbeat repeats: the recording, or nothing.
    private var standing = Told()
    private var saidAt = Date.distantPast
    /// The call last turned away, which is said once.
    private var turnedAway: Told?
    private var declines: Set<String> = []
    private var posts: Task<Void, Never>?
    private var telling: Task<Void, Never>?
    private var writing: Task<Void, Never>?

    init(
        env: Env, held: URL, terminal: Terminal, capture: Capture, finisher: Finisher, source: ConsentSource,
        people: People?, now: @escaping @Sendable () -> Date, send: AsyncStream<Beat>.Continuation, tracker: Tracker
    ) {
        self.env = env
        self.held = held
        self.terminal = terminal
        self.capture = capture
        self.finisher = finisher
        self.source = source
        self.people = people
        self.now = now
        self.send = send
        self.tracker = tracker
    }

    mutating func tick() async {
        if now() >= next { await ask() }
        if !shut && now().timeIntervalSince(saidAt) >= heartbeat { tell(standing) }
    }

    private mutating func ask() async {
        let sent = now()
        let read: Result<Reading, Error>
        do { read = .success(try await source.read()) } catch { read = .failure(error) }
        let refused = refusal(read)
        shut = refused != nil
        if let refused, !saidShut { terminal.say(refused) }
        if case .success = read { saidShut = false } else if shut { saidShut = true }
        next = sent + (shut ? backOff : poll)

        let usable = Tracker.usable(read, now: now())
        var verdict = Verdict.allow
        if let usable {
            if unrecovered { recover(usable) }
            pass(on: usable)
            if usable.why == .noneLive { turnedAway = nil }
            if usable.clean, let people { verdict = await people.mayRecord(usable.guests) }
        }
        let hearing = call.map { $0.heard || now().timeIntervalSince($0.session.started) < patience } ?? true
        switch tracker.step(read: read, sent: sent, now: now(), hearing: hearing, people: verdict) {
        case .idle: try? tracker.save(env.work)
        case .refuse(let room, let stop): turnAway(room, stop)
        case .start(let room): await begin(room)
        case .keep: if !persist() { await abandon() }
        case .end: await end()
        }
    }

    /// What a killed watch left is cut back before anything is waited for, so declined audio never
    /// waits on disk for a read.
    mutating func cutBack() {
        let found = unfinished(in: env.work).compactMap { folder in (try? Session.read(folder)).map { (folder, $0) } }
        let left = Set(recoverable(in: env.work).map(\.lastPathComponent))
        for (folder, session) in found where !left.contains(folder.lastPathComponent) {
            report(session, settled: false)
        }
    }

    /// Sessions a killed watch left, cut back by what this first usable read adds, and written up.
    private mutating func recover(_ read: Reading) {
        unrecovered = false
        for folder in unfinished(in: env.work) {
            guard var session = try? Session.read(folder), var watched = session.watched else { continue }
            let before = watched.keepUntil
            watched.withdraw(read)
            session.vouch(watched, held: held)
            do { try session.save(folder) } catch {
                try? FileManager.default.removeItem(at: folder)
                continue
            }
            if watched.keepUntil < before { tracker.stop(watched.room, at: now()) }
            report(session, settled: true)
        }
        for folder in recoverable(in: env.work) where (try? Session.read(folder))?.watched != nil {
            writeUpLater(folder)
        }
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
        guard away != turnedAway, recordingLock(in: env.work) != nil else { return }
        turnedAway = away
        tell(away)
    }

    private mutating func begin(_ room: String) async {
        guard let recording = recordingLock(in: env.work) else { return tracker.forget() }
        turnedAway = nil
        do {
            let (folder, lock) = try newSession(in: env.work, at: now())
            let session = Session(started: now(), consentAt: now(), me: env.me, with: [], notes: env.notes.path)
            call = Call(folder: folder, lock: lock, recording: recording, session: session)
            // What it vouched for is on disk before there is any audio.
            guard persist() else { throw CocoaError(.fileWriteUnknown) }
            let send = send
            try await capture.start(
                you: folder.appendingPathComponent("you.caf"), them: folder.appendingPathComponent("them.caf"),
                events: { send.yield(.capture($0)) })
            // Offsets count from the capture's start, which is now.
            let started = now()
            call?.session.started = started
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
        await capture.stop()
        if let folder = call?.folder { try? FileManager.default.removeItem(at: folder) }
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
        if let folder = close() { writeUpLater(folder) }
    }

    /// Lets go of the call that ended. Its folder, when something of it may be written up.
    private mutating func close() -> URL? {
        guard let call else { return nil }
        self.call = nil
        let settled = settle(call.folder)
        report(call.session, settled: settled)
        return settled ? call.folder : nil
    }

    private mutating func report(_ session: Session, settled: Bool) {
        guard let watched = session.watched else { return }
        let kept = settled ? Kept(keepUntil: watched.keepUntil, started: session.started, stop: watched.stop) : Kept.none
        tell(Told(room: watched.room, state: .stopped, reason: Reason(watched.stop), kept: kept))
    }

    private mutating func writeUpLater(_ folder: URL) {
        let (before, terminal, finisher) = (writing, terminal, finisher)
        writing = Task {
            await before?.value
            _ = await writeUp(folder, terminal: terminal, finisher: finisher)
        }
    }

    /// Posts go one at a time and are never waited for, so a slow one cannot widen the gap between
    /// polls.
    private mutating func tell(_ told: Told) {
        saidAt = now()
        let (before, source) = (posts, source)
        posts = Task {
            await before?.value
            await source.post(room: told.room, state: told.state, reason: told.reason, kept: told.kept)
        }
    }

    /// A call still being recorded is left as it stands for the next start.
    mutating func quit() async {
        if call != nil {
            await capture.stop()
            call = nil
        }
        // From here Ctrl-C ends the process; a write-up it cuts short is done at the next start.
        terminal.stopListening()
        await posts?.value
        await telling?.value
        await writing?.value
    }
}

/// The line for a token that no sooner poll will mend.
private func refusal(_ read: Result<Reading, Error>) -> String? {
    guard case .failure(let error) = read else { return nil }
    switch error as? ConsentError {
    case .status(401): return "The consent source refused the token. Trying again every 30 seconds."
    case .noToken: return "There is no token in the file meetings.watch names. Trying again every 30 seconds."
    default: return nil
    }
}
