import AVFoundation
import Foundation
import Testing

@testable import MeetCore

private let t0 = Date(timeIntervalSince1970: 1_796_000_000)
private let room = "abcdefghijklmnopqrst"
private let other = "tsrqponmlkjihgfedcba"
private let alice = "0123456789abcdef0123456789abcdef"
private let bea = "fedcba9876543210fedcba9876543210"

private struct Guest {
    let pid: String
    var ok = true
    var here = true
    var label: String?
}

/// What the consent source answers a poll with.
private enum Answer {
    case live(room: String, guests: [Guest] = [Guest(pid: alice)], why: String? = nil, hold: Bool = false)
    case nobody
    case status(Int)
}

/// Waits for `done`, which something running on its own brings about.
@discardableResult
private func until(_ done: @Sendable () -> Bool) async -> Bool {
    for _ in 0..<5000 {
        if done() { return true }
        try? await Task.sleep(for: .milliseconds(2))
    }
    return done()
}

/// The consent source at the far end of the wire: it answers as scripted by the seconds since the
/// test began, and keeps every request.
private final class FakeMeet: @unchecked Sendable {
    struct Request {
        let path: String
        let method: String
        let headers: [String: String]
        let body: Data?
        let at: TimeInterval
    }

    private let lock = NSLock()
    private var all: [Request] = []
    private let clock: Clock
    var script: @Sendable (TimeInterval) -> Answer = { _ in .nobody }
    var extra: [String: any Sendable] = [:]
    /// How far the source's clock runs ahead.
    var ahead: TimeInterval = 0

    init(_ clock: Clock) { self.clock = clock }

    var requests: [Request] { lock.withLock { all } }
    var polls: [TimeInterval] { requests.filter { $0.method == "GET" }.map(\.at) }

    /// The state posts, each as its fields.
    var posts: [[String: String]] {
        requests.filter { $0.method == "POST" }.map { request in
            let object = (try? JSONSerialization.jsonObject(with: request.body ?? Data())) as? [String: Any] ?? [:]
            return object.compactMapValues { $0 as? String }
        }
    }

    var transport: Transport {
        { asked in
            let (path, method, headers, body) = (asked.path, asked.method, asked.headers, asked.body)
            let at = self.clock.now().timeIntervalSince(t0)
            self.lock.withLock { self.all.append(Request(path: path, method: method, headers: headers, body: body, at: at)) }
            if method == "POST" { return (204, Data()) }
            let answer = self.script(at)
            let stamp = Int(((self.clock.now().timeIntervalSince1970 + self.ahead) * 1000).rounded())
            var live: [String: Any] = ["asOf": stamp, "presenceAt": stamp, "marginMs": 6000, "hold": false]
            switch answer {
            case .status(let status): return (status, Data())
            case .nobody:
                live.merge(["room": NSNull(), "clean": false, "why": "none_live", "guests": [Any]()]) { $1 }
            case .live(let room, let guests, let why, let hold):
                let clean = why == nil && guests.allSatisfy { $0.ok || !$0.here }
                live.merge(["room": room, "clean": clean, "hold": hold]) { $1 }
                if !clean { live["why"] = why ?? "guest_declined" }
                live["guests"] = guests.map { guest -> [String: Any] in
                    var row: [String: Any] = ["pid": guest.pid, "ok": guest.ok, "here": guest.here, "label": guest.label ?? NSNull()]
                    row.merge(self.extra) { $1 }
                    return row
                }
            }
            live.merge(self.extra) { $1 }
            return (200, try JSONSerialization.data(withJSONObject: live))
        }
    }

    var source: ConsentClient { ConsentClient(transport: transport, token: { "device-token" }) }

    /// Waits for what has been said to arrive: a post is on its way on its own.
    func posted(_ fields: [String: String], times: Int = 1) async -> Bool {
        await until { self.posts.filter { $0 == fields }.count >= times }
    }
}

/// Records as long as the clock says: its tracks are written when it stops.
private final class ClockCapture: Capture, @unchecked Sendable {
    private let lock = NSLock()
    private let clock: Clock
    private var recording: (you: URL, them: URL, since: Date, send: @Sendable (CaptureEvent) -> Void)?
    private(set) var starts = 0
    private(set) var stops = 0
    private(set) var atStart: [Session?] = []
    private(set) var atStop: [Session?] = []
    var fails = false
    /// How long, by the test's clock, capture takes to start.
    var slow: TimeInterval = 0
    /// How long the Mac sleeps while capture starts.
    var sleeps: TimeInterval = 0
    var stopped: @Sendable (URL) -> Void = { _ in }
    var starting: @Sendable (URL) -> Void = { _ in }
    /// Where both tracks begin; nil sends no word of it.
    var offset: TimeInterval? = 0
    private(set) var folderAtStop: [Bool] = []
    /// Which sides have something to say, by the seconds since the test began.
    var loud: @Sendable (Side, TimeInterval) -> Bool = { _, _ in true }

    init(_ clock: Clock) { self.clock = clock }

    var folder: URL? { lock.withLock { recording?.you.deletingLastPathComponent() } }

    struct NoDevice: LocalizedError {
        var errorDescription: String? { "no microphone here" }
    }

    func start(you: URL, them: URL, events: @escaping @Sendable (CaptureEvent) -> Void) async throws -> TimeInterval {
        let before = try? Session.read(you.deletingLastPathComponent())
        lock.withLock {
            starts += 1
            atStart.append(before)
        }
        if fails { throw NoDevice() }
        clock.advance(slow + sleeps)
        lock.withLock { recording = (you, them, clock.now(), events) }
        starting(you.deletingLastPathComponent())
        if let offset {
            events(.started(.you, offset: offset))
            events(.started(.them, offset: offset))
        }
        return sleeps
    }

    func pulse() {
        guard let recording = lock.withLock({ recording }) else { return }
        for side in [Side.you, Side.them] {
            recording.send(.level(side, loud(side, clock.now().timeIntervalSince(t0)) ? 0.5 : 0))
        }
    }

    func stop() async {
        guard let recording = lock.withLock({ recording }) else { return }
        let session = try? Session.read(recording.you.deletingLastPathComponent())
        let there = FileManager.default.fileExists(atPath: recording.you.deletingLastPathComponent().path)
        lock.withLock { folderAtStop.append(there) }
        let seconds = clock.now().timeIntervalSince(recording.since)
        try? writeAudio(recording.you, seconds: seconds)
        try? writeAudio(recording.them, seconds: seconds)
        stopped(recording.you.deletingLastPathComponent())
        lock.withLock {
            stops += 1
            atStop.append(session)
            self.recording = nil
        }
    }
}

/// Keeps how long each track it was given is.
private final class LengthTranscriber: Transcriber, @unchecked Sendable {
    private let lock = NSLock()
    private var given: [(path: String, seconds: Double)] = []
    var lengths: [Double] { lock.withLock { given.map(\.seconds) } }
    var paths: [String] { lock.withLock { given.map(\.path) } }

    func transcribe(_ audio: URL, locale: Locale) async throws -> [Heard] {
        let file = try AVAudioFile(forReading: audio)
        let seconds = Double(file.length) / file.fileFormat.sampleRate
        lock.withLock { given.append((audio.path, seconds)) }
        return []
    }
}

private struct NoTurns: Diariser {
    func turns(_ audio: URL) async throws -> [Turn] { [] }
}

private struct Rig {
    let folders: Folders
    var env: Env
    let held: URL
    let clock = Clock()
    let meet: FakeMeet
    let capture: ClockCapture
    var terminal: Terminal = FakeTerminal(key: nil)
    /// The lines, when the terminal is the scripted one.
    var said: FakeTerminal { terminal as! FakeTerminal }
    let transcriber = LengthTranscriber()

    init() throws {
        folders = try Folders()
        held = folders.root.appendingPathComponent("held")
        try FileManager.default.createDirectory(at: held, withIntermediateDirectories: true)
        var env = folders.env
        env.held = held
        self.env = env
        meet = FakeMeet(clock)
        capture = ClockCapture(clock)
    }

    /// Watches for `seconds` of the test's clock, then ends the watch. `each` runs between ticks.
    @discardableResult
    func watch(
        _ seconds: TimeInterval, source: ConsentSource? = nil, people: People? = nil, finisher: Finisher? = nil,
        now: (@Sendable () -> Date)? = nil, each: @escaping @Sendable (TimeInterval) async -> Void = { _ in }
    ) async -> Int32 {
        let (env, clock, capture, terminal) = (env, clock, capture, terminal)
        let finisher = finisher ?? Engines(transcriber: transcriber, diariser: NoTurns())
        let source = source ?? meet.source
        let now = now ?? { clock.now() }
        let began = clock.now()
        let (over, end) = AsyncStream<Void>.makeStream()
        let running = Task {
            let code = await MeetCore.watch(
                env: env, terminal: terminal, capture: capture, finisher: finisher, source: source,
                people: people, now: now, steady: { clock.now().timeIntervalSince(t0) },
                pause: { tick in
                    clock.advance(Double(tick.components.attoseconds) / 1e18 + Double(tick.components.seconds))
                    capture.pulse()
                    await each(clock.now().timeIntervalSince(t0))
                    if clock.now().timeIntervalSince(began) >= seconds {
                        end.yield()
                        try? await Task.sleep(for: .seconds(3600))
                    } else {
                        await Task.yield()
                    }
                })
            end.yield()
            return code
        }
        for await _ in over { break }
        running.cancel()
        let code = await running.value
        // A call that ended is written up on its own, and holds its session until it is. A folder on
        // its way out may lose its lock file before its session.
        let work = env.work
        await until {
            ((try? FileManager.default.contentsOfDirectory(atPath: work.path)) ?? [])
                .map { work.appendingPathComponent($0) }
                .allSatisfy {
                    Session.file(in: $0) == nil
                        || FileManager.default.fileExists(atPath: $0.appendingPathComponent("lock").path) && !FileLock.held($0)
                }
        }
        return code
    }

    func notes(_ folder: URL) -> [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).map { name in
            (try? String(contentsOf: folder.appendingPathComponent(name), encoding: .utf8)) ?? ""
        }
    }

    /// A call a watch was recording when it was killed: forty seconds of audio, vouched for to thirty.
    func killed(
        firstSeen: [String: TimeInterval] = [alice: 0], notOk: Set<String> = [], stop: Stop? = nil, ago: TimeInterval = 100
    ) throws -> URL {
        let started = clock.now() - ago
        let folder = try folders.left("20261203-090000", started: started)
        var session = try Session.read(folder)
        var watched = Watched(room: room, cleanUntil: started + 30)
        watched.firstSeen = firstSeen.mapValues { started + $0 }
        watched.notOk = notOk
        watched.halted = stop
        session.watched = watched
        session.youOffset = 0
        session.themOffset = 0
        try session.save(folder)
        try writeAudio(folder.appendingPathComponent("you.caf"), seconds: 40)
        try writeAudio(folder.appendingPathComponent("them.caf"), seconds: 40)
        return folder
    }
}

private func calling(_ room: String = room, until: TimeInterval) -> @Sendable (TimeInterval) -> Answer {
    { $0 < until ? .live(room: room) : .nobody }
}

/// Alice from the start, Bea from 20 s, and at 30 s Bea says no.
private let beaDeclines: @Sendable (TimeInterval) -> Answer = { at in
    if at < 20 { return .live(room: room) }
    return .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: at < 30)])
}

private func close(_ lengths: [Double], _ seconds: Double) -> Bool {
    !lengths.isEmpty && lengths.allSatisfy { abs($0 - seconds) < 0.01 }
}

@Test func `an all-clean call writes one note when the host leaves`() async throws {
    let rig = try Rig()
    rig.meet.script = calling(until: 20)
    #expect(await rig.watch(40) == 0)
    #expect(rig.capture.starts == 1)
    #expect(rig.notes(rig.env.notes).count == 1)
    #expect(rig.notes(rig.held).isEmpty)
    #expect(rig.folders.sessions.isEmpty)
    // The last clean read was sent at 18 s, and the margin is 6.
    #expect(close(rig.transcriber.lengths, 12))
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "ended", "kept": "all"]))
    let changes = rig.meet.posts.filter { $0["state"] != "idle" }
    #expect(changes.first == ["room": room, "state": "recording"])
    #expect(changes.last == ["room": room, "state": "stopped", "reason": "ended", "kept": "all"])
}

@Test func `a guest declined from the first poll starts nothing and posts stopped guest_declined`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice, ok: false)]) }
    await rig.watch(40)
    #expect(rig.capture.starts == 0)
    #expect(rig.folders.sessions.isEmpty)
    // Said once, however long it stays so.
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]))
    #expect(rig.meet.posts.filter { $0["state"] == "stopped" } == [["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]])
}

@Test func `a guest at read N leaves audio only before their firstSeen less the margin`() async throws {
    let rig = try Rig()
    rig.meet.script = beaDeclines
    await rig.watch(50)
    #expect(close(rig.transcriber.lengths, 14))
    #expect(rig.transcriber.lengths.count == 2)
    #expect(rig.notes(rig.env.notes).count == 1)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "part"]))
    // The room was stopped: it does not start again, though it goes on being live.
    #expect(rig.capture.starts == 1)
}

@Test func `a guest who withdraws after leaving ends capture at that read and the note says why`() async throws {
    let rig = try Rig()
    rig.meet.script = { at in
        if at < 20 { return .live(room: room) }
        return .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: at < 30, here: at < 26)])
    }
    final class Seen: @unchecked Sendable { var stops: [TimeInterval: Int] = [:] }
    let (seen, capture) = (Seen(), rig.capture)
    await rig.watch(50, each: { at in
        if at == 29.5 || at == 31 { seen.stops[at] = capture.stops }
    })
    #expect(seen.stops == [29.5: 0, 31: 1])
    #expect(close(rig.transcriber.lengths, 14))
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "part"]))
    #expect(!rig.meet.requests.contains { $0.at > 30 && String(decoding: $0.body ?? Data(), as: UTF8.self).contains("recording") })
    #expect(rig.notes(rig.env.notes).allSatisfy { $0.contains("because a guest asked not to be recorded") })
    #expect(rig.notes(rig.env.notes).count == 1)
}

/// Killed between saving what a read said and deciding from it, a watch leaves the no and no stop.
@Test func `a recovered session whose saved history already holds a no is told as stopped by it`() async throws {
    let rig = try Rig()
    _ = try rig.killed(firstSeen: [alice: 0, bea: 10], notOk: [bea])
    await rig.watch(20)
    #expect(close(rig.transcriber.lengths, 4))
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "part"]))
    #expect(!rig.meet.posts.contains { $0["reason"] == "ended" })
    #expect(rig.notes(rig.env.notes).allSatisfy { $0.contains("because a guest asked not to be recorded") })
}

@Test func `a withdrawn consent from a guest present from the start deletes everything and writes no note`() async throws {
    let rig = try Rig()
    rig.meet.script = { .live(room: room, guests: [Guest(pid: alice, ok: $0 < 30)]) }
    await rig.watch(40)
    #expect(rig.transcriber.lengths.isEmpty)
    #expect(rig.notes(rig.env.notes).isEmpty)
    #expect(rig.folders.sessions.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]))
}

@Test func `a watch session's notes folder is the vault meetings folder`() async throws {
    let rig = try Rig()
    rig.meet.script = calling(until: 20)
    let finisher = FakeFinisher()
    await rig.watch(30, finisher: finisher)
    #expect(finisher.finished.map(\.notes) == [rig.env.notes.path])
    #expect(finisher.finished.first?.with == [])
}

@Test func `a held read writes the note to held, not the vault`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 20 ? .live(room: room, hold: $0 >= 6 && $0 < 8) : .nobody }
    await rig.watch(30)
    #expect(rig.notes(rig.env.notes).isEmpty)
    #expect(rig.notes(rig.held).count == 1)
}

@Test func `no consent-source value reaches a line, a post body or the transcriber`() async throws {
    let rig = try Rig()
    rig.meet.extra = ["name": "Planted Extra"]
    rig.meet.script = { at in
        if at < 20 { return .live(room: room, guests: [Guest(pid: bea)]) }
        return .live(room: room, guests: [Guest(pid: bea)], why: "Planted Why")
    }
    await rig.watch(40)
    await until { rig.meet.posts.contains { $0["state"] == "stopped" } }
    let posted = rig.meet.requests.compactMap(\.body).map { String(decoding: $0, as: UTF8.self) }
    let seen = [rig.said.everything] + posted + rig.transcriber.paths + rig.notes(rig.env.notes)
    #expect(!rig.transcriber.paths.isEmpty)
    for planted in ["Planted", bea] {
        #expect(!seen.contains { $0.contains(planted) }, "\(planted)")
    }
}

@Test func label_is_never_logged_or_posted() async throws {
    let rig = try Rig()
    rig.meet.script = { at in
        if at >= 40 { return .nobody }
        let first = Guest(pid: alice, label: "Planted Label")
        if at < 20 { return .live(room: room, guests: [first]) }
        return .live(room: room, guests: [first, Guest(pid: bea, ok: at < 30, label: "Other Label")])
    }
    let brain = FakePeople()
    brain.status = 0
    await rig.watch(50, people: BrainPeople(brain: "/usr/local/bin/brain", spawn: brain.spawn))
    await until { rig.meet.posts.contains { $0["state"] == "stopped" } }
    let posted = rig.meet.requests.compactMap(\.body).map { String(decoding: $0, as: UTF8.self) }
    let saved = (rig.capture.atStart + rig.capture.atStop).compactMap { $0 }.map { String(decoding: (try? JSONEncoder().encode($0)) ?? Data(), as: UTF8.self) }
    let state = try String(contentsOf: rig.env.work.appendingPathComponent("watch-state.json"), encoding: .utf8)
    let seen = [rig.said.everything, state] + posted + saved + rig.transcriber.paths + rig.notes(rig.env.notes)
    #expect(!rig.transcriber.paths.isEmpty && !saved.isEmpty)
    #expect(!seen.contains { $0.contains("Label") })
}

@Test func `brain is asked about each clean read and told of each guest's no once`() async throws {
    let rig = try Rig()
    rig.meet.script = { at in
        let gone = Guest(pid: "00000000000000000000000000000000", ok: false, here: false, label: "Gone Example")
        let guests = [Guest(pid: alice, label: "Sam Example"), Guest(pid: bea, ok: at < 10, label: "Lee Example")]
        return .live(room: room, guests: at < 10 ? guests : guests + [gone])
    }
    let brain = FakePeople()
    await rig.watch(40, people: BrainPeople(brain: "/usr/local/bin/brain", spawn: brain.spawn))
    let commands = brain.started.map { $0.arguments.last ?? "" }
    // Clean reads at 0, 2, 4, 6 and 8 s.
    #expect(commands.filter { $0 == "may-record" }.count == 5)
    #expect(commands.filter { $0 == "note-decline" }.count == 1)
}

@Test func `brain's no starts nothing, and a failed note of a guest's no names nobody`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice, label: "Sam Example")]) }
    let brain = FakePeople()
    brain.status = 1
    brain.output = Data("{\"verdict\":\"deny\",\"pids\":[\"\(alice)\"]}".utf8)
    await rig.watch(20, people: BrainPeople(brain: "/usr/local/bin/brain", spawn: brain.spawn))
    #expect(rig.capture.starts == 0)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]))

    let second = try Rig()
    second.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice, ok: false, label: "Sam Example")]) }
    brain.status = 2
    await second.watch(20, people: BrainPeople(brain: "/usr/local/bin/brain", spawn: brain.spawn))
    #expect(second.said.said.count == 1)
    #expect(!second.said.everything.contains("Sam"))
}

@Test func `a room turned away is said again once nobody has been on a call, or a call has been recorded`() async throws {
    let declined = Answer.live(room: room, guests: [Guest(pid: alice, ok: false)])
    let turnedAway = ["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]

    let empty = try Rig()
    empty.meet.script = { $0 >= 10 && $0 < 20 ? .nobody : declined }
    await empty.watch(30)
    #expect(await empty.meet.posted(turnedAway, times: 2))
    #expect(empty.meet.posts.filter { $0 == turnedAway }.count == 2)

    let between = try Rig()
    between.meet.script = { at in
        if at >= 6 && at < 20 { return .live(room: other, guests: [Guest(pid: bea, ok: at < 14)]) }
        return declined
    }
    await between.watch(30)
    #expect(between.capture.starts == 1)
    #expect(await between.meet.posted(turnedAway, times: 2))
    #expect(between.meet.posts.filter { $0 == turnedAway }.count == 2)
}

@Test func `a missing token file starts nothing and says so on one line`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    var env = rig.env
    env.watchURL = "https://consent.example"
    env.tokenFile = rig.folders.root.appendingPathComponent("no-token").path
    let client = try source(env, transport: { _ in rig.meet.transport })
    await rig.watch(100, source: client)
    #expect(rig.capture.starts == 0)
    #expect(rig.meet.requests.isEmpty)
    #expect(rig.said.said.count == 1)
    #expect(rig.said.everything.contains("token"))
}

@Test func `the token is read from its file for every request`() async throws {
    let rig = try Rig()
    let file = rig.folders.root.appendingPathComponent("token")
    try Data("first\n".utf8).write(to: file)
    var env = rig.env
    env.watchURL = "https://consent.example/base"
    env.tokenFile = file.path
    final class Base: @unchecked Sendable { var url: URL? }
    let base = Base()
    let client = try source(env, transport: { base.url = $0; return rig.meet.transport })
    _ = try await client.read()
    try Data("second\n".utf8).write(to: file)
    _ = try await client.read()
    try Data("  \n".utf8).write(to: file)
    await #expect(throws: ConsentError.noToken) { try await client.read() }
    await until { rig.meet.requests.count >= 2 }
    #expect(rig.meet.requests.map { $0.headers["Authorization"] } == ["Bearer first", "Bearer second"])
    #expect(base.url?.absoluteString == "https://consent.example/base")
}

@Test func `a named source that cannot be used is an error and never no source`() throws {
    var env = Env(notes: URL(fileURLWithPath: "/n"), work: URL(fileURLWithPath: "/w"), me: "robin")
    let transport: (URL) -> Transport = { _ in { _ in (200, Data()) } }
    #expect(try configuredSource(env, transport: transport) == nil)
    env.tokenFile = "/brain/token"
    env.watchURL = "http://consent.example"
    #expect(throws: SourceError.notHTTPS) { try configuredSource(env, transport: transport) }
    env.watchURL = "https://consent.example"
    #expect(try configuredSource(env, transport: transport) != nil)
    env.tokenFile = "token"
    #expect(throws: SourceError.relativeTokenFile) { try configuredSource(env, transport: transport) }
}

/// One answer that takes `after`, whatever is done to whoever waits for it, and word that it landed.
/// The limit of the late-answer tests: every answer on time has to beat it, on a busy machine too.
private let lateLimit = Duration.seconds(5)

private final class Late: Sendable {
    private let landed: AsyncStream<Void>
    private let land: AsyncStream<Void>.Continuation
    private let released: AsyncStream<Void>
    private let release: AsyncStream<Void>.Continuation

    init() {
        (landed, land) = AsyncStream.makeStream()
        (released, release) = AsyncStream.makeStream()
    }

    /// Holds an answer until `wait` asks for it, whatever is done to whoever waits for it. One never
    /// asked for lands after a minute, so a client that waits on it fails and does not hang.
    func take() async {
        await Task.detached { [released, release] in
            let latest = Task {
                try await Task.sleep(for: .seconds(60))
                release.yield()
            }
            for await _ in released { break }
            latest.cancel()
        }.value
        land.yield()
    }

    func wait() async {
        release.yield()
        for await _ in landed { break }
    }
}

/// What is left of the call that stopped at the poll twenty seconds in: what the read before it
/// vouched for, less the margin, said once and written up once.
private func endedAtTwenty(_ rig: Rig) async {
    #expect(rig.capture.starts == 1 && rig.capture.stops == 1)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "unreachable", "kept": "part"]))
    #expect(rig.meet.posts.filter { $0["state"] == "stopped" } == [["room": room, "state": "stopped", "reason": "unreachable", "kept": "part"]])
    #expect(rig.transcriber.lengths == [12, 12])
}

@Test func `an answer that comes after the limit is unreachable, and moves nothing when it lands`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    let (late, wire, clock) = (Late(), rig.meet.transport, rig.clock)
    let source = ConsentClient(
        transport: { request in
            if request.method == "GET" && clock.now().timeIntervalSince(t0) == 20 { await late.take() }
            return try await wire(request)
        }, patience: lateLimit, token: { "device-token" })
    await rig.watch(40, source: source, each: { if $0 == 30 { await late.wait() } })
    await endedAtTwenty(rig)
}

@Test func `an allow that comes after the limit is not clean, and moves nothing when it lands`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice, label: "Sam Example")]) }
    let (brain, late, clock) = (FakePeople(), Late(), rig.clock)
    let people = BrainPeople(brain: "/usr/local/bin/brain", patience: lateLimit) { run in
        clock.now().timeIntervalSince(t0) == 20 ? Slow(late: late) : try brain.spawn(run)
    }
    await rig.watch(40, people: people, each: { if $0 == 30 { await late.wait() } })
    await endedAtTwenty(rig)
}

/// A brain whose allow comes after the limit.
private struct Slow: Spawned {
    let late: Late

    func result() async -> (status: Int32, output: Data) {
        await late.take()
        return (0, Data(#"{"verdict":"allow"}"#.utf8))
    }

    func terminate() {}
}

@Test func `an http source is refused`() throws {
    var env = Env(notes: URL(fileURLWithPath: "/n"), work: URL(fileURLWithPath: "/w"), me: "robin")
    let transport: (URL) -> Transport = { _ in { _ in (200, Data()) } }
    #expect(throws: SourceError.unset) { try source(env, transport: transport) }
    env.tokenFile = "/brain/token"
    for address in ["http://consent.example", "ftp://consent.example", "consent.example", "https:", ""] {
        env.watchURL = address
        #expect(throws: SourceError.notHTTPS, "\(address)") { try source(env, transport: transport) }
    }
    env.watchURL = "https://consent.example"
    #expect(throws: Never.self) { try source(env, transport: transport) }
    env.tokenFile = "~/token"
    #expect(throws: Never.self) { try source(env, transport: transport) }
    env.tokenFile = "token"
    #expect(throws: SourceError.relativeTokenFile) { try source(env, transport: transport) }
}

@Test func `requests hit only the two paths with only the four body keys`() async throws {
    let rig = try Rig()
    rig.meet.script = beaDeclines
    await rig.watch(60)
    await until { rig.meet.posts.contains { $0["state"] == "stopped" } }
    let requests = rig.meet.requests
    #expect(Set(requests.map { "\($0.method) \($0.path)" }) == ["GET /device/live", "POST /device/state"])
    let keys = requests.compactMap(\.body).flatMap { ((try? JSONSerialization.jsonObject(with: $0)) as? [String: Any] ?? [:]).keys }
    #expect(Set(keys) == ["room", "state", "reason", "kept"])
    #expect(requests.filter { $0.method == "GET" }.allSatisfy { $0.body == nil })
}

@Test func `silence is fed from capture levels: 30 quiet seconds on both sides ends the call as no_sound`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    rig.capture.loud = { _, _ in false }
    await rig.watch(60)
    #expect(rig.capture.stops == 1)
    #expect(rig.folders.sessions.isEmpty)
    #expect(rig.transcriber.lengths.isEmpty)
    await until { rig.meet.posts.contains { $0["state"] == "stopped" } }
    let stopped = rig.meet.requests.filter { $0.method == "POST" && String(decoding: $0.body ?? Data(), as: UTF8.self).contains("no_sound") }
    #expect(stopped.count == 1)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "no_sound", "kept": "none"]))
    #expect((rig.capture.atStop.first??.watched?.silent) == true)
}

@Test func `one quiet side, or quiet after something was heard, does not end the call`() async throws {
    typealias Loud = @Sendable (Side, TimeInterval) -> Bool
    let oneSide: Loud = { side, _ in side == .you }
    let early: Loud = { side, at in side == .them && at < 4 }
    for loud in [oneSide, early] {
        let rig = try Rig()
        rig.meet.script = { _ in .live(room: room) }
        rig.capture.loud = loud
        await rig.watch(60)
        #expect(rig.capture.starts == 1)
        #expect(!rig.meet.posts.contains { $0["state"] == "stopped" })
    }
}

@Test func `a persistent 401 backs off to one attempt per 30 seconds and logs one line`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .status(401) }
    await rig.watch(100)
    // The one read at start, before anything is recovered, is the first attempt.
    #expect(rig.meet.polls == [0, 30, 60, 90])
    #expect(rig.meet.posts.isEmpty)
    #expect(rig.said.said.count == 1)
}

@Test func `a token that works again is polled every 2 seconds again`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 10 ? .status(401) : .nobody }
    await rig.watch(40)
    #expect(Array(rig.meet.polls.prefix(4)) == [0, 30, 32, 34])
}

@Test func `a token turned down again after working is said again`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 10 || $0 >= 40 ? .status(401) : .nobody }
    await rig.watch(50)
    #expect(rig.said.said.count == 2)
}

@Test func `the loop posts idle every 15 seconds`() async throws {
    let rig = try Rig()
    await rig.watch(59)
    await until { rig.meet.posts.count >= 4 }
    #expect(rig.meet.posts == Array(repeating: ["state": "idle"], count: 4))
    #expect(rig.meet.polls.count >= 29)
}

@Test func `a recording is said again every 15 seconds`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(44)
    await until { rig.meet.posts.count >= 3 }
    #expect(rig.meet.posts == Array(repeating: ["room": room, "state": "recording"], count: 3))
}

@Test func `a killed recorder is finished on the next start with no prompt`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    await rig.watch(10)
    // Vouched for to 30 s, less the margin.
    #expect(close(rig.transcriber.lengths, 24))
    #expect(rig.notes(rig.env.notes).count == 1)
    #expect(rig.folders.sessions.isEmpty)
    #expect(!rig.said.everything.contains("?"))
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "ended", "kept": "all"]))
}

@Test func `a killed recorder is cut at start and written up only after a read that can be used`() async throws {
    let rig = try Rig()
    let folder = try rig.killed()
    rig.meet.script = { $0 < 20 ? .status(500) : .nobody }
    final class Seen: @unchecked Sendable {
        var onDisk: Double?
        var transcribed: [Double]?
    }
    let seen = Seen()
    let transcriber = rig.transcriber
    await rig.watch(30, each: { at in
        if at == 1 {
            let file = try? AVAudioFile(forReading: folder.appendingPathComponent("you.caf"))
            seen.onDisk = file.map { Double($0.length) / $0.fileFormat.sampleRate }
        }
        if at == 18 { seen.transcribed = transcriber.lengths }
    })
    #expect(seen.onDisk == 24)
    #expect(seen.transcribed == [])
    #expect(close(rig.transcriber.lengths, 24))
}

@Test func `a killed call with nothing to keep is gone at start and posted so`() async throws {
    let rig = try Rig()
    _ = try rig.killed(notOk: [alice])
    rig.meet.script = { _ in .status(500) }
    await rig.watch(4)
    #expect(rig.folders.sessions.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]))
}

@Test func `a recovered session is tried once, even when writing it up fails`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    let finisher = FakeFinisher()
    finisher.fails = true
    await rig.watch(20, finisher: finisher)
    #expect(finisher.finished.count == 1)
    #expect(rig.folders.sessions.count == 1)
}

@Test func `a fresh read that holds the room moves a recovered note to held`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    rig.meet.script = { $0 < 20 ? .live(room: room, hold: true) : .nobody }
    await rig.watch(30)
    #expect(rig.notes(rig.env.notes).isEmpty)
    // The recovered half and the one recorded since.
    #expect(rig.notes(rig.held).count == 2)
}

/// The consent source, with the word that a call is being recorded held up on the way by `held`.
private func slowToHearOfRecording(_ rig: Rig, held: @escaping @Sendable () async -> Void) -> ConsentClient {
    let wire = rig.meet.transport
    return ConsentClient(
        transport: { request in
            if request.body.map({ String(decoding: $0, as: UTF8.self).contains("recording") }) == true { await held() }
            return try await wire(request)
        }, patience: .seconds(60), token: { "device-token" })
}

@Test func `a post waits for the one said before it`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 10 ? .live(room: room) : .nobody }
    let (gate, open) = AsyncStream<Void>.makeStream()
    let source = slowToHearOfRecording(rig) {
        await Task.detached { for await _ in gate { break } }.value
    }
    // Long after the call has ended, and what was said of its end has had time to overtake.
    await rig.watch(
        24, source: source,
        each: { at in
            if at != 20 { return }
            try? await Task.sleep(for: .milliseconds(200))
            open.yield()
        })
    await until { rig.meet.posts.count >= 2 }
    let states = rig.meet.posts.compactMap { $0["state"] }
    #expect(Array(states.prefix(2)) == ["recording", "stopped"])
}

@Test func `a fresh read can only shorten a recovered session`() async throws {
    let clean = try Rig()
    _ = try clean.killed(firstSeen: [alice: 0, bea: 10])
    clean.meet.script = { $0 < 4 ? .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea)]) : .nobody }
    await clean.watch(10)
    #expect(close(clean.transcriber.lengths, 24))

    let withdrawn = try Rig()
    _ = try withdrawn.killed(firstSeen: [alice: 0, bea: 10])
    withdrawn.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: false)]) }
    await withdrawn.watch(4)
    #expect(close(withdrawn.transcriber.lengths, 4))
    #expect(await withdrawn.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "part"]))
}

@Test func `a room a fresh read took from is not recorded again`() async throws {
    let rig = try Rig()
    _ = try rig.killed(firstSeen: [alice: 0, bea: 10])
    // Bea said no while nothing was watching, and the room reads clean again after the first read.
    rig.meet.script = { at in .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: at > 0)]) }
    await rig.watch(20)
    #expect(rig.capture.starts == 0)
}

@Test func `watch start leaves a hand run's recording alone`() async throws {
    let rig = try Rig()
    let folder = try rig.folders.left("20261203-080000", started: rig.clock.now() - 100)
    let finisher = FakeFinisher()
    await rig.watch(4, finisher: finisher)
    #expect(rig.folders.sessions == [folder.lastPathComponent])
    #expect(finisher.finished.isEmpty)
}

@Test func `two calls back to back keep separate firstSeen`() async throws {
    let rig = try Rig()
    rig.meet.script = { at in
        if at < 20 { return .live(room: room) }
        if at < 30 { return .nobody }
        return at < 50 ? .live(room: other, guests: [Guest(pid: bea)]) : .nobody
    }
    let finisher = FakeFinisher()
    await rig.watch(60, finisher: finisher)
    #expect(finisher.finished.map { $0.watched.map { Array($0.firstSeen.keys) } } == [[alice], [bea]])
    #expect(rig.capture.starts == 2)
}

@Test func `a session has what it vouched for before capture begins, and every read is saved`() async throws {
    let rig = try Rig()
    rig.meet.script = beaDeclines
    final class Seen: @unchecked Sendable { var clean: [Date] = [] }
    let seen = Seen()
    let capture = rig.capture
    await rig.watch(40, each: { at in
        if at == 12, let folder = capture.folder, let watched = (try? Session.read(folder))?.watched { seen.clean.append(watched.cleanUntil) }
    })
    #expect(rig.capture.atStart.first??.watched?.room == room)
    #expect(seen.clean == [t0 + 10] || seen.clean == [t0 + 12])
    // The read that ended the call is on disk before the capture is stopped.
    #expect(rig.capture.atStop.first??.watched?.notOk == [bea])
    #expect(rig.capture.atStop.first??.watched?.keepUntil == t0 + 14)
}

@Test func `a call whose history cannot be saved keeps nothing`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    let capture = rig.capture
    await rig.watch(40, each: { at in
        guard at == 20, let folder = capture.folder else { return }
        let file = folder.appendingPathComponent("watch.json")
        try? FileManager.default.removeItem(at: file)
        try? FileManager.default.createDirectory(at: file, withIntermediateDirectories: false)
    })
    #expect(rig.capture.stops == 1)
    // Given up, so off the disk before capture is waited for: a kill there leaves nothing.
    #expect(rig.capture.folderAtStop == [false])
    #expect(rig.capture.starts == 1)
    #expect(rig.folders.sessions.isEmpty)
    #expect(rig.transcriber.lengths.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "no_sound", "kept": "none"]))
}

@Test func `a call whose last read cannot be saved keeps nothing`() async throws {
    let rig = try Rig()
    rig.meet.script = beaDeclines
    let capture = rig.capture
    await rig.watch(40, each: { at in
        // The read at 30 s ends the call.
        guard at == 30, let folder = capture.folder else { return }
        let file = folder.appendingPathComponent("watch.json")
        try? FileManager.default.removeItem(at: file)
        try? FileManager.default.createDirectory(at: file, withIntermediateDirectories: false)
    })
    #expect(rig.folders.sessions.isEmpty)
    #expect(rig.transcriber.lengths.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "no_sound", "kept": "none"]))
}

@Test func `a call whose audio can be neither cut nor removed is not written up`() async throws {
    let rig = try Rig()
    rig.meet.script = beaDeclines
    rig.capture.stopped = { try? FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: $0.path) }
    await rig.watch(40)
    let folder = rig.env.work.appendingPathComponent(try #require(rig.folders.sessions.first))
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path)
    #expect(rig.transcriber.lengths.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]))
}

@Test func `offsets count from when capture has started`() async throws {
    let rig = try Rig()
    rig.meet.script = beaDeclines
    rig.capture.slow = 3
    await rig.watch(50)
    let watched = try #require(rig.capture.atStop.first??.watched)
    #expect(close(rig.transcriber.lengths, watched.keepUntil.timeIntervalSince(t0) - 3))
}

@Test func `a capture that cannot start leaves nothing and is not tried again`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    rig.capture.fails = true
    await rig.watch(40)
    #expect(rig.capture.starts == 1)
    #expect(rig.folders.sessions.isEmpty)
    #expect(rig.said.said.count == 1)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "no_sound", "kept": "none"]))
    #expect(rig.meet.posts.filter { $0["state"] == "stopped" } == [["room": room, "state": "stopped", "reason": "no_sound", "kept": "none"]])
}

/// A watch ends only by being killed: whatever it was recording, the next start finds on disk.
@Test func `a watch killed mid-call has the call cut back and finished by the next start`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(20)
    #expect(rig.capture.stops == 0)
    #expect(rig.transcriber.lengths.isEmpty)
    let folder = rig.env.work.appendingPathComponent(try #require(rig.folders.sessions.first))
    // What had reached the disk when it died.
    for track in ["you.caf", "them.caf"] { try writeAudio(folder.appendingPathComponent(track), seconds: 20) }
    rig.meet.script = { _ in .nobody }
    await rig.watch(10)
    #expect(close(rig.transcriber.lengths, 12))
    #expect(rig.notes(rig.env.notes).count == 1)
    #expect(rig.folders.sessions.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "ended", "kept": "all"]))
}

/// A terminal nothing may be typed at: a watch under launchd has an empty stdin, which listening
/// for keys would read as a quit.
private final class Untyped: Terminal, Sendable {
    var interactive: Bool { false }
    func say(_ line: String) {}
    func ask(_ prompt: String) -> String? {
        Issue.record("a watch asked a question")
        return nil
    }
    func status(_ line: String) {}
    func keys() -> AsyncStream<Key> {
        Issue.record("a watch listened for keys")
        return AsyncStream { $0.finish() }
    }
    func stopListening() {}
}

@Test func `a watch never listens for a key`() async throws {
    var rig = try Rig()
    rig.terminal = Untyped()
    rig.meet.script = { $0 < 20 ? .live(room: room) : .nobody }
    await rig.watch(40)
    #expect(rig.capture.stops == 1)
    #expect(try #require(rig.meet.polls.last) >= 38)
}

@Test func `the recording lock is held while recording and only then`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 >= 10 && $0 < 30 ? .live(room: room) : .nobody }
    final class Seen: @unchecked Sendable { var free: [TimeInterval: Bool] = [:] }
    let seen = Seen()
    let work = rig.env.work
    await rig.watch(50, each: { at in
        if [6, 20, 44].contains(at) { seen.free[at] = recordingLock(in: work) != nil }
    })
    #expect(seen.free == [6: true, 20: false, 44: true])
}

@Test func `watch holds the lock from Step.start until trim finishes`() async throws {
    let rig = try Rig()
    // A guest who arrives at ten seconds and says no leaves the call before them to be kept.
    rig.meet.script = {
        $0 < 10 ? .live(room: room) : .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: false)])
    }
    final class Seen: @unchecked Sendable {
        var free: [String: Bool] = [:]
        var folder: URL?
    }
    let (seen, gate, work) = (Seen(), Gate(), rig.env.work)
    let (inside, cutting) = AsyncStream<Bool>.makeStream()
    rig.capture.starting = { _ in seen.free["start"] = recordingLock(in: work) != nil }
    rig.capture.stopped = { folder in
        seen.free["before the cut"] = recordingLock(in: work) != nil
        seen.folder = folder
        // The second track is a pipe: the cut stands in its open until a writer comes, and in its
        // read until that writer leaves.
        let pipe = folder.appendingPathComponent("them.caf").path
        unlink(pipe)
        guard mkfifo(pipe, 0o600) == 0 else { return cutting.finish() }
        DispatchQueue.global().async {
            let writer = open(pipe, O_WRONLY)
            cutting.yield(recordingLock(in: work) != nil)
            close(writer)
        }
    }
    await rig.watch(
        30, finisher: gate,
        each: { at in
            if at == 6 { seen.free["mid-call"] = recordingLock(in: work) != nil }
            if at != 20 { return }
            seen.free["after"] = recordingLock(in: work) != nil
            let folder = seen.folder!
            let session = try? Session.read(folder)
            let vouched = session.flatMap { call in call.ended?.timeIntervalSince(call.started) }
            let you = try? AVAudioFile(forReading: folder.appendingPathComponent("you.caf"))
            let length = you.map { Double($0.length) / $0.fileFormat.sampleRate }
            #expect(length != nil && vouched != nil && abs((length ?? 0) - (vouched ?? 0)) < 0.001 && (length ?? 0) < 10)
            #expect(!FileManager.default.fileExists(atPath: folder.appendingPathComponent("them.caf").path))
            gate.open()
        })
    // Lets the writer go if no cut ever opened the pipe, so that shows as a failure and not a hang.
    let reader = seen.folder.map { open($0.appendingPathComponent("them.caf").path, O_RDONLY | O_NONBLOCK) }
    var held = inside.makeAsyncIterator()
    #expect(await held.next() == false)
    reader.map { _ = close($0) }
    #expect(seen.free == ["start": false, "mid-call": false, "before the cut": false, "after": true])
}

@Test func `watch does not start while a hand run is recording`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    final class Hand: @unchecked Sendable {
        var lock: FileLock?
        var startsWhileHeld = 0
    }
    let hand = Hand()
    hand.lock = recordingLock(in: rig.env.work)
    #expect(hand.lock != nil)
    let (capture, meet) = (rig.capture, rig.meet)
    await rig.watch(30, each: { at in
        guard at == 20 else { return }
        hand.startsWhileHeld = capture.starts + meet.posts.filter { $0["room"] != nil }.count
        hand.lock = nil
    })
    #expect(hand.startsWhileHeld == 0)
    // The room was not stopped: once the hand run is done it is recorded.
    #expect(rig.capture.starts == 1)
}

@Test func `a refused room is not posted while a hand run is recording`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice, ok: false)]) }
    let lock = recordingLock(in: rig.env.work)
    await rig.watch(20)
    #expect(lock != nil)
    #expect(!rig.meet.posts.contains { $0["room"] != nil })
}

@Test func `the recording lock of a killed process is free`() throws {
    let folders = try Folders()
    #expect(recordingLock(in: folders.env.work) != nil)
    let holder = Process()
    holder.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
    holder.arguments = [
        "-MFcntl=:flock", "-e", "open(my $f, '+<', $ARGV[0]) or die; flock($f, LOCK_EX) or die; $| = 1; print 'held'; sleep 60",
        folders.env.work.appendingPathComponent("recording/lock").path,
    ]
    let said = Pipe()
    holder.standardOutput = said
    try holder.run()
    #expect(String(decoding: said.fileHandleForReading.availableData, as: UTF8.self) == "held")
    #expect(recordingLock(in: folders.env.work) == nil)
    kill(holder.processIdentifier, SIGKILL)
    holder.waitUntilExit()
    #expect(recordingLock(in: folders.env.work) != nil)
}

@Test func `watch without a held folder refuses`() async throws {
    var rig = try Rig()
    rig.env.held = nil
    #expect(await rig.watch(4) == 1)
    #expect(rig.meet.requests.isEmpty)
}

@Test func `an idle watch does not block a hand run`() async throws {
    let rig = try Rig()
    let (env, capture, source, clock) = (rig.env, rig.capture, rig.meet.source, rig.clock)
    let watching = Task {
        await MeetCore.watch(
            env: env, terminal: FakeTerminal(key: .stop), capture: capture, finisher: FakeFinisher(), source: source,
            people: nil, now: { clock.now() }, steady: { clock.now().timeIntervalSince(t0) },
            pause: { _ in
                clock.advance(0.5)
                try? await Task.sleep(for: .microseconds(200))
            })
    }
    for _ in 0..<1000 where rig.meet.polls.count < 3 { try await Task.sleep(for: .milliseconds(5)) }
    #expect(rig.meet.polls.count >= 3)
    let byHand = FakeCapture()
    let code = await record(
        env: env, terminal: FakeTerminal(["y", ""]), capture: byHand, finisher: FakeFinisher(), source: source,
        now: { clock.now() }, steady: seconds(clock), tick: .milliseconds(5))
    watching.cancel()
    _ = await watching.value
    #expect(code == 0)
    #expect(byHand.starts == 1)
    #expect(capture.starts == 0)
}

/// Waits to be let through, as a long transcription does.
private final class Gate: Finisher, @unchecked Sendable {
    private let lock = NSLock()
    private var isOpen = false
    func open() { lock.withLock { isOpen = true } }

    func finish(_ folder: URL, _ session: Session) async throws -> URL {
        while !lock.withLock({ isOpen }) { try await Task.sleep(for: .milliseconds(2)) }
        return folder
    }
}

/// Looks at what is on disk each time it is asked about a call.
private final class Looking: People, @unchecked Sendable {
    private let lock = NSLock()
    private let capture: ClockCapture
    private(set) var seen: [(guests: Int, notOk: Set<String>)] = []

    init(_ capture: ClockCapture) { self.capture = capture }

    func mayRecord(_ guests: [Seat]) async -> Verdict {
        if let folder = capture.folder, let watched = (try? Session.read(folder))?.watched {
            lock.withLock { seen.append((guests.count, watched.notOk)) }
        }
        return .allow
    }

    func noteDecline(room: String, name: String) async -> Bool { true }
}

@Test func `a recovered session whose withdrawal cannot be saved is never written up`() async throws {
    let rig = try Rig()
    let folder = try rig.killed(firstSeen: [alice: 0, bea: 10])
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path) }
    rig.meet.script = { at in
        // The folder stops taking writes between the cut at start and the first read.
        if at == 0 { try? FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: folder.path) }
        return .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: at >= 4)])
    }
    await rig.watch(20)
    #expect(rig.transcriber.lengths.isEmpty)
    #expect(rig.notes(rig.env.notes).isEmpty)
    #expect(rig.capture.starts == 0)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"]))
}

@Test func `a watch that stays up still expires old audio`() async throws {
    let rig = try Rig()
    try rig.folders.left("20261127-080000", started: rig.clock.now() - 6 * 86400)
    let clock = rig.clock
    await rig.watch(2 * 86400 + 20, each: { if $0 == 10 { clock.advance(2 * 86400) } })
    #expect(rig.folders.sessions.isEmpty)
}

@Test func `a call whose start time cannot be saved is never said to be recording`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    rig.capture.offset = nil
    rig.capture.starting = { folder in
        let file = folder.appendingPathComponent("watch.json")
        try? FileManager.default.removeItem(at: file)
        try? FileManager.default.createDirectory(at: file, withIntermediateDirectories: false)
    }
    await rig.watch(10)
    #expect(!rig.meet.posts.contains { $0["state"] == "recording" })
    #expect(rig.folders.sessions.isEmpty)
}

@Test func `offsets are on disk before the next poll`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    rig.capture.offset = 0.25
    final class Seen: @unchecked Sendable { var offsets: [Double?] = [] }
    let seen = Seen()
    let capture = rig.capture
    await rig.watch(4, each: { at in
        guard at == 1, let folder = capture.folder, let session = try? Session.read(folder) else { return }
        seen.offsets = [session.youOffset, session.themOffset]
    })
    #expect(seen.offsets == [0.25, 0.25])
}

@Test func `a read is judged once, so brain is asked about every read that starts a call`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice, label: "Sam Example")]) }
    // Too far ahead to use when it arrives, and near enough a moment later.
    rig.meet.ahead = 10.3
    let brain = FakePeople()
    brain.status = 1
    brain.output = Data("{\"verdict\":\"deny\",\"pids\":[\"\(alice)\"]}".utf8)
    let clock = rig.clock
    await rig.watch(20, people: BrainPeople(brain: "/usr/local/bin/brain", spawn: brain.spawn), now: {
        clock.advance(0.2)
        return clock.now()
    })
    #expect(rig.capture.starts == 0)
}

@Test func `what a read says of the people is on disk before brain is asked`() async throws {
    let rig = try Rig()
    rig.meet.script = { at in
        at < 6 ? .live(room: room) : .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: false, here: false)])
    }
    let people = Looking(rig.capture)
    await rig.watch(12, people: people)
    let first = try #require(people.seen.first { $0.guests == 2 })
    #expect(first.notOk == [bea])
}

@Test func `a read of two live calls does not use up the one recovery`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    rig.meet.script = { $0 < 20 ? .live(room: room, guests: [], why: "multiple") : .nobody }
    final class Seen: @unchecked Sendable { var transcribed: [Double]? }
    let seen = Seen()
    let transcriber = rig.transcriber
    await rig.watch(30, each: { if $0 == 18 { seen.transcribed = transcriber.lengths } })
    #expect(seen.transcribed == [])
    #expect(close(rig.transcriber.lengths, 24))
}

@Test func `a call waiting to be written up stays locked`() async throws {
    let rig = try Rig()
    rig.meet.script = { at in
        if at < 20 { return .live(room: room) }
        if at < 30 { return .nobody }
        return at < 50 ? .live(room: other, guests: [Guest(pid: bea)]) : .nobody
    }
    let gate = Gate()
    final class Seen: @unchecked Sendable { var unlocked: Int? }
    let seen = Seen()
    let work = rig.env.work
    await rig.watch(70, finisher: gate, each: { at in
        guard at == 66 else { return }
        seen.unlocked = unfinished(in: work).count
        gate.open()
    })
    #expect(rig.capture.starts == 2)
    #expect(seen.unlocked == 0)
}

@Test func `a room whose saved call was stopped is not recorded again after a kill`() async throws {
    let rig = try Rig()
    _ = try rig.killed(stop: .guestDeclined)
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(20)
    #expect(rig.capture.starts == 0)
}

/// The Mac's wall clock, set apart from the time that passes.
private final class Wall: @unchecked Sendable {
    private let lock = NSLock()
    private var off: TimeInterval = 0
    var step: TimeInterval {
        get { lock.withLock { off } }
        set { lock.withLock { off = newValue } }
    }
}

@Test(arguments: [5.0, -5.0])
func `a wall clock stepped during a call moves no cut`(step: TimeInterval) async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 20 ? .live(room: room) : .nobody }
    let (wall, clock) = (Wall(), rig.clock)
    await rig.watch(40, now: { clock.now() + wall.step }, each: { if $0 == 10 { wall.step = step } })
    #expect(close(rig.transcriber.lengths, 12))
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "ended", "kept": "all"]))
}

@Test func `a wall clock set back past the skew ends the call and the polls keep their pace`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    let (wall, clock) = (Wall(), rig.clock)
    await rig.watch(30, now: { clock.now() + wall.step }, each: { if $0 == 20 { wall.step = -11 } })
    #expect(rig.meet.polls.filter { $0 >= 20 }.prefix(3) == [20, 22, 24])
    #expect(close(rig.transcriber.lengths, 12))
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "unreachable", "kept": "part"]))
}

@Test func `the stopped rooms are written only when they change`() async throws {
    let rig = try Rig()
    await rig.watch(20)
    #expect(!FileManager.default.fileExists(atPath: rig.env.work.appendingPathComponent("watch-state.json").path))
}

@Test func `stopped rooms that cannot be saved are said once`() async throws {
    let rig = try Rig()
    try FileManager.default.createDirectory(at: rig.env.work.appendingPathComponent("watch-state.json"), withIntermediateDirectories: true)
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(20)
    #expect(rig.said.everything.components(separatedBy: "stopped rooms could not be saved").count == 2)
}

private func left(_ folder: URL) throws -> Double {
    let file = try AVAudioFile(forReading: folder.appendingPathComponent("you.caf"))
    return Double(file.length) / file.fileFormat.sampleRate
}

@Test func `stopping a watch cuts back what it left with no further start`() async throws {
    let rig = try Rig()
    let folder = try rig.killed(stop: .guestDeclined)
    let byHand = try rig.folders.left("20261203-100000", started: rig.clock.now())
    #expect(await settleLeft(in: rig.env.work, terminal: FakeTerminal()) == 0)
    #expect(try left(folder) == 24)
    #expect(try String(contentsOf: byHand.appendingPathComponent("you.caf"), encoding: .utf8) == "synthetic")
    #expect(rig.meet.requests.isEmpty)
    #expect(rig.transcriber.lengths.isEmpty)
    // Its room stays stopped for the next watch, whatever becomes of the session.
    try FileManager.default.removeItem(at: folder)
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(20)
    #expect(rig.capture.starts == 0)
}

@Test func `a settle waits for the watch being stopped to let go of its call`() async throws {
    let rig = try Rig()
    let folder = try rig.killed()
    var lock = FileLock(folder)
    let going = Task { [lock] in
        try? await Task.sleep(for: .milliseconds(200))
        withExtendedLifetime(lock) {}
    }
    lock = nil
    // The wait is far longer than the hold, however late a busy machine ends it.
    #expect(await settleLeft(in: rig.env.work, terminal: FakeTerminal(), patience: .seconds(60)) == 0)
    await going.value
    #expect(try left(folder) == 24)
}

@Test func `a settle cuts what it can and fails over a call that is not let go`() async throws {
    let rig = try Rig()
    let kept = try rig.killed()
    let free = rig.env.work.appendingPathComponent("20261203-100000")
    try FileManager.default.copyItem(at: kept, to: free)
    let lock = FileLock(kept)
    let code = await settleLeft(in: rig.env.work, terminal: FakeTerminal(), patience: .milliseconds(100))
    withExtendedLifetime(lock) {}
    #expect(code == 1)
    #expect(try left(free) == 24)
    #expect(try left(kept) == 40)
}

/// Writes up through `engines`, noting whether a watch could have started meanwhile.
private final class Free: Finisher, @unchecked Sendable {
    let engines: Engines
    let work: URL
    private(set) var seen: [Bool] = []

    init(_ rig: Rig) {
        engines = Engines(transcriber: rig.transcriber, diariser: NoTurns())
        work = rig.env.work
    }

    func finish(_ folder: URL, _ session: Session) async throws -> URL {
        seen.append(recordingLock(in: work) != nil)
        return try await engines.finish(folder, session)
    }
}

/// A hand run against `rig`'s source, each read of it taking two seconds of the test's clock, until
/// the run ends itself or Enter is pressed `press` seconds in.
private func byHand(
    _ rig: Rig, _ finisher: Finisher, answers: [String] = ["y", ""], press: TimeInterval = 60, key: Key = .stop,
    wall: Wall = Wall(), listening: (@Sendable () -> Void)? = nil,
    script: @escaping @Sendable (TimeInterval) -> Answer
) async -> (code: Int32, said: FakeTerminal) {
    let terminal = FakeTerminal(answers, key: nil)
    terminal.listening = listening
    // Enter, should neither the script nor the run itself end it. Only a hung run waits this out.
    let backstop = Task {
        try await Task.sleep(for: .seconds(60))
        terminal.press(.stop)
    }
    defer { backstop.cancel() }
    let clock = rig.clock
    rig.meet.script = { at in
        clock.advance(2)
        if at >= press { terminal.press(key) }
        return script(at)
    }
    let code = await record(
        env: rig.env, terminal: terminal, capture: rig.capture, finisher: finisher, source: rig.meet.source,
        now: { clock.now() + wall.step }, steady: seconds(clock), tick: .milliseconds(5), poll: .milliseconds(1))
    return (code, terminal)
}

@Test(arguments: [true, false])
func `a hand run ends when a meet call starts and keeps what came before it`(agreed: Bool) async throws {
    let rig = try Rig()
    // Offsets and the cut count from when capture has started, not from the consent.
    rig.capture.slow = 5
    let finisher = Free(rig)
    let run = await byHand(rig, finisher) { at in
        at < 20 ? .nobody : .live(room: room, guests: [Guest(pid: alice, ok: agreed)])
    }
    #expect(run.code == 0)
    #expect(close(rig.transcriber.lengths, 6))
    #expect(finisher.seen == [true])
    #expect(run.said.everything.contains("a meet call is on"))
}

@Test func `a hand run ends when its source can no longer be reached`() async throws {
    let rig = try Rig()
    let run = await byHand(rig, Free(rig)) { $0 < 20 ? .nobody : .status(500) }
    #expect(run.code == 0)
    #expect(close(rig.transcriber.lengths, 10))
    #expect(run.said.everything.contains("the consent check could not be reached"))
}

@Test func `a hand run told to go on without the source is not ended by its silence`() async throws {
    let rig = try Rig()
    let run = await byHand(rig, Free(rig), answers: ["n", "y", ""], press: 40) { _ in .status(500) }
    #expect(run.code == 0)
    #expect(rig.transcriber.lengths.count == 2 && rig.transcriber.lengths.allSatisfy { $0 >= 38 })
}

@Test func `a meet call ends a hand run that went on without the source, keeping up to the last empty read`() async throws {
    let rig = try Rig()
    let run = await byHand(rig, Free(rig), answers: ["n", "y", ""]) { at in
        if at < 10 { return .status(500) }
        return at < 20 ? .nobody : .live(room: room)
    }
    #expect(run.code == 0)
    #expect(close(rig.transcriber.lengths, 10))

    let never = try Rig()
    let cut = await byHand(never, Free(never), answers: ["n", "y", ""]) { $0 < 20 ? .status(500) : .live(room: room) }
    #expect(cut.code == 0)
    #expect(cut.said.said.last == "Nothing was kept: a meet call is on and the recording could not be cut to before it.")
    #expect(never.transcriber.lengths.isEmpty)
    #expect(never.folders.sessions.isEmpty)
}

/// A released brain meet writes up any session it knows, uncut.
@Test func `a hand run cut by a meet call is saved with its limit where a released brain meet does not look`() async throws {
    let rig = try Rig()
    final class Seen: @unchecked Sendable { var files: [String] = [] }
    let seen = Seen()
    final class Begun: @unchecked Sendable { var files: [String] = [] }
    let begun = Begun()
    rig.capture.starting = { begun.files = ((try? FileManager.default.contentsOfDirectory(atPath: $0.path)) ?? []).filter { $0.hasSuffix(".json") } }
    rig.capture.stopped = { seen.files = ((try? FileManager.default.contentsOfDirectory(atPath: $0.path)) ?? []).filter { $0.hasSuffix(".json") } }
    let finisher = FakeFinisher()
    finisher.fails = true
    let run = await byHand(rig, finisher) { $0 < 20 ? .nobody : .live(room: room) }
    #expect(run.code == 1)
    // Limited before there is any audio, as well as after.
    #expect(begun.files == ["watch.json"] && seen.files == ["watch.json"])
    // Limited by the source, and still a call a person asked about and no meet call.
    let session = try #require(finisher.finished.first)
    #expect(session.watched.map { $0.room == nil } == true)
    let written = note(session, lines: [])
    #expect(written.contains("asked: ") && !written.contains("source: meet"))
}

@Test func `a hand run whose limit cannot be saved keeps nothing`() async throws {
    let rig = try Rig()
    rig.capture.starting = { folder in
        let file = folder.appendingPathComponent("watch.json")
        try? FileManager.default.removeItem(at: file)
        try? FileManager.default.createDirectory(at: file, withIntermediateDirectories: false)
    }
    let finisher = FakeFinisher()
    let run = await byHand(rig, finisher) { $0 < 20 ? .nobody : .live(room: room) }
    #expect(run.code == 0)
    #expect(finisher.finished.isEmpty)
    #expect(rig.folders.sessions.isEmpty)
    #expect(run.said.said.last == "Nothing was kept: the recording could not be saved.")
}

@Test func `a wall clock stepped while capture starts moves no cut`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 20 ? .live(room: room) : .nobody }
    let (wall, clock) = (Wall(), rig.clock)
    rig.capture.starting = { _ in wall.step = 5 }
    await rig.watch(40, now: { clock.now() + wall.step })
    #expect(close(rig.transcriber.lengths, 12))
}

@Test func `a wall clock stepped during a quiet start does not shorten the wait for sound`() async throws {
    let rig = try Rig()
    rig.meet.script = { $0 < 40 ? .live(room: room) : .nobody }
    rig.capture.loud = { _, at in at >= 24 }
    let (wall, clock) = (Wall(), rig.clock)
    await rig.watch(60, now: { clock.now() + wall.step }, each: { if $0 == 6 { wall.step = 9.5 } })
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "ended", "kept": "all"]))
}

@Test func `a wall clock stepped during a hand run moves no cut`() async throws {
    let rig = try Rig()
    let wall = Wall()
    rig.capture.starting = { _ in wall.step = 5 }
    let run = await byHand(rig, Free(rig), wall: wall) { $0 < 20 ? .nobody : .live(room: room) }
    #expect(run.code == 0)
    #expect(close(rig.transcriber.lengths, 10))
}

@Test func `stopped rooms as saved are not written again`() async throws {
    let rig = try Rig()
    _ = try rig.killed(stop: .guestDeclined)
    rig.meet.script = { _ in .status(500) }
    let state = rig.env.work.appendingPathComponent("watch-state.json")
    await rig.watch(20, each: { if $0 == 10 { try? FileManager.default.removeItem(at: state) } })
    #expect(!FileManager.default.fileExists(atPath: state.path))

    let again = try Rig()
    let kept = again.env.work.appendingPathComponent("watch-state.json")
    try JSONEncoder().encode(["r9": again.clock.now()]).write(to: kept)
    let past = Date(timeIntervalSince1970: 0)
    try FileManager.default.setAttributes([.modificationDate: past], ofItemAtPath: kept.path)
    again.meet.script = { _ in .status(500) }
    await again.watch(20)
    #expect(try FileManager.default.attributesOfItem(atPath: kept.path)[.modificationDate] as? Date == past)
}

@Test func `stopped rooms that cannot be saved again are said again`() async throws {
    let rig = try Rig()
    let state = rig.env.work.appendingPathComponent("watch-state.json")
    try FileManager.default.createDirectory(at: state, withIntermediateDirectories: true)
    rig.meet.script = { $0 < 20 ? .live(room: room) : .nobody }
    await rig.watch(30, each: { at in
        if at == 10 { try? FileManager.default.removeItem(at: state) }
        if at == 14 {
            try? FileManager.default.removeItem(at: state)
            try? FileManager.default.createDirectory(at: state, withIntermediateDirectories: true)
        }
    })
    #expect(rig.said.everything.components(separatedBy: "stopped rooms could not be saved").count == 3)
}

@Test func `a settle that cannot keep a room stopped fails and says so`() async throws {
    let rig = try Rig()
    _ = try rig.killed(stop: .guestDeclined)
    try FileManager.default.createDirectory(at: rig.env.work.appendingPathComponent("watch-state.json"), withIntermediateDirectories: true)
    let terminal = FakeTerminal()
    #expect(await settleLeft(in: rig.env.work, terminal: terminal) == 1)
    #expect(terminal.everything.contains("stopped rooms could not be saved"))
}

@Test func `a hand run whose limit can be neither saved nor removed is not written up`() async throws {
    let rig = try Rig()
    rig.capture.starting = { try? FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: $0.path) }
    defer {
        for folder in rig.folders.sessions {
            try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: rig.env.work.appendingPathComponent(folder).path)
        }
    }
    let finisher = FakeFinisher()
    let run = await byHand(rig, finisher) { $0 < 20 ? .nobody : .live(room: room) }
    #expect(run.code == 0)
    #expect(finisher.finished.isEmpty)
}

@Test func `a hand run stops asking once it has stopped recording`() async throws {
    let rig = try Rig()
    final class Slow: Finisher, @unchecked Sendable {
        let meet: FakeMeet
        var during = 0
        init(_ meet: FakeMeet) { self.meet = meet }
        func finish(_ folder: URL, _ session: Session) async throws -> URL {
            let before = meet.polls.count
            try await Task.sleep(for: .milliseconds(200))
            during = meet.polls.count - before
            return folder
        }
    }
    let finisher = Slow(rig.meet)
    _ = await byHand(rig, finisher, press: 20) { _ in .nobody }
    // One read may have been on its way.
    #expect(finisher.during <= 1)
}

@Test func `a hand run whose token is turned down asks as rarely as watch does and says so once`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .status(401) }
    let terminal = FakeTerminal(["n", "y", ""], key: nil)
    let stop = Task {
        await until { terminal.everything.contains("refused the token") }
        try await Task.sleep(for: .milliseconds(600))
        terminal.press(.stop)
    }
    let clock = rig.clock
    _ = await record(
        env: rig.env, terminal: terminal, capture: rig.capture, finisher: FakeFinisher(), source: rig.meet.source,
        now: { clock.now() }, steady: seconds(clock), tick: .milliseconds(5), poll: .milliseconds(10))
    stop.cancel()
    // The first ask, then one every fifteen polls' worth.
    #expect(rig.meet.polls.count <= 8)
    #expect(terminal.everything.components(separatedBy: "refused the token").count == 2)
}

@Test func `a guest who tightens after a crash loses the half recorded before it too`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(20)
    let folder = rig.env.work.appendingPathComponent(try #require(rig.folders.sessions.first))
    for track in ["you.caf", "them.caf"] { try writeAudio(folder.appendingPathComponent(track), seconds: 20) }
    rig.meet.script = { .live(room: room, guests: [Guest(pid: alice, ok: $0 < 30)]) }
    await rig.watch(20)
    #expect(rig.capture.starts == 2)
    #expect(rig.transcriber.lengths.isEmpty)
    #expect(rig.notes(rig.env.notes).isEmpty)
    #expect(rig.folders.sessions.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "none"], times: 2))
}

@Test func `a recovered call waits, locked, until its room is over`() async throws {
    let rig = try Rig()
    let folder = try rig.killed()
    // Gone for one read at 8 s, which is a reconnect, and for good from 20 s.
    rig.meet.script = { $0 == 8 || $0 >= 20 ? .nobody : .live(room: room) }
    final class Seen: @unchecked Sendable {
        var transcribed: [Double]?
        var loose: [String]?
        var there = false
    }
    let seen = Seen()
    let (transcriber, work) = (rig.transcriber, rig.env.work)
    await rig.watch(30, each: { at in
        guard at == 18 else { return }
        seen.transcribed = transcriber.lengths
        seen.loose = unfinished(in: work).map(\.lastPathComponent)
        seen.there = Session.file(in: folder) != nil
    })
    #expect(seen.transcribed == [])
    #expect(seen.loose == [] && seen.there)
    // Vouched for to 30 s, less the margin; and the half recorded since, to 18 s less the margin.
    #expect(rig.transcriber.lengths.map { $0.rounded() }.sorted() == [12, 12, 24, 24])
    #expect(rig.folders.sessions.isEmpty, "\(rig.folders.sessions.map { ($0, (try? FileManager.default.contentsOfDirectory(atPath: rig.env.work.appendingPathComponent($0).path)) ?? []) }) \((rig.terminal as? FakeTerminal)?.said ?? [])")
}

@Test func `a recovered call is written up as soon as another room is live`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    rig.meet.script = { _ in .live(room: other) }
    await rig.watch(4)
    #expect(close(rig.transcriber.lengths, 24))
}

@Test func `a recovered call is written up once its room is stopped`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    rig.meet.script = { $0 < 10 ? .live(room: room) : .status(500) }
    final class Seen: @unchecked Sendable { var transcribed: [Double]? }
    let seen = Seen()
    let transcriber = rig.transcriber
    await rig.watch(16, each: { if $0 == 9 { seen.transcribed = transcriber.lengths } })
    #expect(seen.transcribed == [])
    #expect(rig.transcriber.lengths.contains { abs($0 - 24) < 0.01 })
}

@Test func `a wider margin read after a crash is taken from the recovered half`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    rig.meet.extra = ["marginMs": 10000]
    rig.meet.script = { $0 < 4 ? .live(room: room) : .nobody }
    await rig.watch(10)
    #expect(close(rig.transcriber.lengths, 20))
    // A margin takes from what is kept and says nothing against the room.
    #expect(rig.capture.starts == 1)
}

/// A guest who joins and is told of late must not be in what is kept: the cut stands back from the
/// last empty read by the widest margin the run was given, and never by less than 6 s.
@Test(arguments: [(6000, 6000, 26.0), (1000, 1000, 26.0), (10000, 6000, 22.0), (6000, 10000, 22.0)])
func `a hand run stands back from its last empty read by the margin`(first: Int, later: Int, kept: Double) async throws {
    let rig = try Rig()
    let meet = rig.meet
    // Joined at 30 s, and told of 5 s later.
    let run = await byHand(rig, Free(rig)) { at in
        meet.extra = ["marginMs": at == 0 ? first : later]
        return at < 35 ? .nobody : .live(room: room)
    }
    #expect(run.code == 0)
    // Capture starts at 2 s, and the last empty read was asked at 34 s.
    #expect(close(rig.transcriber.lengths, kept))
}

/// Bea left before the crash, so the call recorded since never saw them: their no ends it all the
/// same, as it would have ended the one call it is.
@Test func `a no from a guest who left before a crash ends the call recorded since`() async throws {
    let rig = try Rig()
    _ = try rig.killed(firstSeen: [alice: 0, bea: 10])
    rig.meet.script = { .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: $0 < 10, here: false)]) }
    await rig.watch(20)
    #expect(rig.capture.starts == 1 && rig.capture.stops == 1)
    #expect(close(rig.transcriber.lengths, 4))
    #expect(rig.folders.sessions.isEmpty)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "guest_declined", "kept": "part"], times: 2))
}

@Test func `a hand run keeps the widest margin from before it wrote up an old recording`() async throws {
    let rig = try Rig()
    try rig.folders.left("20261203-080000", started: rig.clock.now() - 100)
    let meet = rig.meet
    let run = await byHand(rig, Free(rig), answers: ["y", "y", ""]) { at in
        meet.extra = ["marginMs": at == 0 ? 10000 : 6000]
        return at < 35 ? .nobody : .live(room: room)
    }
    #expect(run.code == 0)
    // Capture starts at 4 s, after two asks, and the last empty read was asked at 34 s.
    #expect(rig.transcriber.lengths.contains { abs($0 - 20) < 0.01 })
}

@Test func `the margin of the read that ends a hand run counts too`() async throws {
    let rig = try Rig()
    let meet = rig.meet
    let run = await byHand(rig, Free(rig)) { at in
        meet.extra = ["marginMs": at < 35 ? 6000 : 10000]
        return at < 35 ? .nobody : .live(room: room)
    }
    #expect(run.code == 0)
    #expect(close(rig.transcriber.lengths, 22))
}

@Test func `a second watch says one is running and asks nothing`() async throws {
    let rig = try Rig()
    let other = FakeMeet(rig.clock)
    let said = FakeTerminal(key: nil)
    let (env, clock, source) = (rig.env, rig.clock, other.source)
    final class Seen: @unchecked Sendable { var code: Int32? }
    let seen = Seen()
    await rig.watch(10, each: { at in
        guard at == 2 else { return }
        let capture = ClockCapture(clock)
        let second = Task {
            await MeetCore.watch(
                env: env, terminal: said, capture: capture, finisher: FakeFinisher(), source: source, people: nil,
                now: { clock.now() }, steady: { clock.now().timeIntervalSince(t0) },
                pause: { _ in try? await Task.sleep(for: .milliseconds(5)) })
        }
        // A watch that went on would never come back by itself.
        try? await Task.sleep(for: .milliseconds(100))
        second.cancel()
        seen.code = await second.value
    })
    #expect(seen.code == 1)
    #expect(other.requests.isEmpty)
    #expect(said.everything.contains("already running"))
}

@Test func `a hand run its source checks does not promise to try a refused token again`() async throws {
    let rig = try Rig()
    let run = await byHand(rig, Free(rig)) { $0 < 20 ? .nobody : .status(401) }
    #expect(run.said.everything.contains("the consent check could not be reached"))
    #expect(!run.said.everything.contains("Trying again"))
}

/// Joined at 30 s and told of at 35 s, with the run ended by hand at 33 s, before any read says so.
@Test(arguments: [true, false])
func `a hand run ended by a key keeps nothing past its last empty read less the margin`(enter: Bool) async throws {
    let rig = try Rig()
    let run = await byHand(rig, Free(rig), press: 33, key: enter ? .stop : .keep) { $0 < 35 ? .nobody : .live(room: room) }
    #expect(run.code == 0)
    if !enter {
        #expect(rig.transcriber.lengths.isEmpty)
        #expect(await retry(env: rig.env, terminal: FakeTerminal(), finisher: Free(rig)) == 0)
    }
    // Capture starts at 2 s, and the last empty read answered before the key was asked at 32 or 34 s.
    let lengths = rig.transcriber.lengths
    #expect(!lengths.isEmpty && lengths.allSatisfy { $0 > 23.99 && $0 < 26.01 })
}

@Test func `a hand run killed on the way is cut by recovery to what its source had vouched for`() async throws {
    let rig = try Rig()
    final class Disk: @unchecked Sendable { var session: (name: String, data: Data)? }
    let (disk, capture) = (Disk(), rig.capture)
    _ = await byHand(rig, FakeFinisher(), press: 36) { at in
        // The session as a kill after the read asked at 32 s would leave it.
        if at >= 33 && disk.session == nil, let folder = capture.folder, let file = Session.file(in: folder),
            let data = try? Data(contentsOf: file)
        {
            disk.session = (file.lastPathComponent, data)
        }
        return .nobody
    }
    let kept = try #require(disk.session)
    let folder = rig.env.work.appendingPathComponent("20261203-110000")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    try kept.data.write(to: folder.appendingPathComponent(kept.name))
    for track in ["you.caf", "them.caf"] { try writeAudio(folder.appendingPathComponent(track), seconds: 31) }
    rig.meet.script = { _ in .nobody }
    let posted = rig.meet.posts.count
    await rig.watch(6)
    // Cut at once, to the read asked at 32 s less the margin; it is no meet call, so nothing is said
    // of it and watch does not write it up.
    #expect(rig.folders.sessions == ["20261203-110000"])
    #expect(abs(try left(folder) - 24) < 0.01)
    #expect(rig.meet.posts.dropFirst(posted).allSatisfy { $0["state"] == "idle" })
}

@Test func `a hand run whose limit can no longer be saved ends there and keeps nothing`() async throws {
    let rig = try Rig()
    let capture = rig.capture
    defer {
        for folder in rig.folders.sessions {
            try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: rig.env.work.appendingPathComponent(folder).path)
        }
    }
    let run = await byHand(rig, Free(rig)) { at in
        if at >= 10, let folder = capture.folder { try? FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: folder.path) }
        return .nobody
    }
    // Nothing can be written there, and nothing deleted.
    #expect(run.said.said.last == "Not written up: the recording could not be saved, and it could not be deleted. brain meet drop deletes it.")
    #expect(rig.transcriber.lengths.isEmpty)
}

@Test func `a call left long ago stops no call in its room today`() async throws {
    let rig = try Rig()
    _ = try rig.killed(stop: .unreachable, ago: 13 * 3600)
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(10)
    #expect(rig.capture.starts == 1)
}

@Test func `a no about a call left long ago still cuts it and ends nothing today`() async throws {
    let rig = try Rig()
    _ = try rig.killed(firstSeen: [alice: 0, bea: 10], ago: 13 * 3600)
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice), Guest(pid: bea, ok: false, here: false)]) }
    await rig.watch(10)
    #expect(rig.capture.starts == 1 && rig.capture.stops == 0)
    #expect(close(rig.transcriber.lengths, 4))
}

@Test func `a left call is handed on twelve hours after its last clean read though the source is gone`() async throws {
    let rig = try Rig()
    _ = try rig.killed()
    rig.meet.script = { $0 == 0 ? .nobody : .status(500) }
    final class Seen: @unchecked Sendable { var transcribed: [Double]? }
    let (seen, clock, transcriber) = (Seen(), rig.clock, rig.transcriber)
    await rig.watch(13 * 3600 + 20, each: { at in
        guard at == 10 else { return }
        seen.transcribed = transcriber.lengths
        clock.advance(13 * 3600)
    })
    #expect(seen.transcribed == [])
    #expect(close(rig.transcriber.lengths, 24))
}

/// A left call stopped long ago says nothing of its room, and does not make a newer stop of that
/// room lapse sooner.
@Test func `an old left call does not shorten a newer stop of its room`() async throws {
    let rig = try Rig()
    _ = try rig.killed(stop: .unreachable, ago: 13 * 3600)
    var tracker = Tracker(rig.env.work)
    tracker.stop(room, at: rig.clock.now())
    try tracker.save(rig.env.work)
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(10)
    #expect(rig.capture.starts == 0)
}

@Test func `stopping a watch does not wait on a hand run that is going on`() async throws {
    let rig = try Rig()
    let folder = try rig.folders.left("20261203-100000", started: rig.clock.now())
    var session = try Session.read(folder)
    session.watched = Watched(room: nil, cleanUntil: rig.clock.now())
    try session.save(folder)
    let going = try #require(FileLock(folder))
    #expect(await settleLeft(in: rig.env.work, terminal: FakeTerminal(), patience: .milliseconds(100)) == 0)
    withExtendedLifetime(going) {}
}

@Test func `nothing is said of a hand run that recovery cut to nothing`() async throws {
    let rig = try Rig()
    let folder = try rig.folders.left("20261203-100000", started: rig.clock.now())
    var session = try Session.read(folder)
    session.watched = Watched(room: nil, cleanUntil: .distantPast)
    try session.save(folder)
    await rig.watch(4)
    #expect(rig.folders.sessions.isEmpty)
    await until { !rig.meet.posts.isEmpty }
    #expect(rig.meet.posts.allSatisfy { $0["state"] == "idle" })
}

@Test func `a hand run with a source and nowhere for a held note is not started`() async throws {
    var rig = try Rig()
    rig.env.held = nil
    let run = await byHand(rig, FakeFinisher()) { _ in .nobody }
    #expect(run.code == 1)
    #expect(rig.capture.starts == 0 && rig.meet.requests.isEmpty)
}

@Test func `a hand run nothing limits is written up though its end cannot be saved`() async throws {
    let rig = try Rig()
    let terminal = FakeTerminal(["y", ""])
    rig.capture.stopped = { try? FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: $0.path) }
    defer {
        for folder in rig.folders.sessions {
            try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: rig.env.work.appendingPathComponent(folder).path)
        }
    }
    // The folder stops taking writes before the run's end is saved.
    rig.capture.starting = { try? FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: $0.path) }
    rig.capture.offset = nil
    let finisher = FakeFinisher()
    let clock = rig.clock
    #expect(await record(env: rig.env, terminal: terminal, capture: rig.capture, finisher: finisher, source: nil, now: { clock.now() }, steady: seconds(clock), tick: .milliseconds(5)) == 0)
    #expect(finisher.finished.count == 1)
}

/// The Mac sleeps for 100 s after the answer to the read asked at 30 s, and a call may have started
/// just before it did.
@Test(arguments: [9.0, 100.0], [false, true])
func `a hand run its source limits ends at a gap in the answers and keeps nothing from it on`(
    asleep: Double, joined: Bool
) async throws {
    let rig = try Rig()
    final class Slept: @unchecked Sendable { var at: TimeInterval? }
    let (slept, clock) = (Slept(), rig.clock)
    let run = await byHand(rig, Free(rig), press: 200) { at in
        if at >= 30 && slept.at == nil {
            slept.at = at
            clock.advance(asleep)
            return .nobody
        }
        return joined && slept.at != nil ? .live(room: room) : .nobody
    }
    #expect(run.code == 0)
    #expect(run.said.everything.contains(joined ? "a meet call is on" : "the consent check could not be reached"))
    // Capture starts at 2 s, and the last read before the sleep was asked at 30 s.
    #expect(close(rig.transcriber.lengths, 22))
}

@Test func `a hand run that sleeps before its first read in the call keeps nothing`() async throws {
    let rig = try Rig()
    let clock = rig.clock
    let run = await byHand(rig, Free(rig), press: 200, listening: { clock.advance(100) }) { _ in .nobody }
    #expect(run.said.everything.contains("the consent check could not be reached"))
    #expect(rig.transcriber.lengths.isEmpty)
}

/// The gap in a run is counted from when it is recorded, however long that took to begin.
@Test func `a capture slow to start is no gap in a hand run`() async throws {
    let rig = try Rig()
    rig.capture.slow = 20
    let run = await byHand(rig, Free(rig)) { _ in .nobody }
    #expect(!run.said.everything.contains("Stopped:"))
    #expect(!rig.transcriber.lengths.isEmpty)
}

@Test func `a later hand run's reads cut nothing from one that ended before it`() async throws {
    let rig = try Rig()
    _ = await byHand(rig, FakeFinisher(), press: 40, key: .keep) { _ in .nobody }
    let folder = rig.env.work.appendingPathComponent(try #require(rig.folders.sessions.first))
    let before = try left(folder)
    rig.meet.extra = ["marginMs": 12000]
    _ = await byHand(rig, FakeFinisher(), answers: ["n", "n"]) { _ in .nobody }
    #expect(try left(folder) == before)
}

@Test func `a hand run whose end cannot be saved says that`() async throws {
    let rig = try Rig()
    let capture = rig.capture
    let run = await byHand(rig, FakeFinisher(), press: 30) { at in
        if at >= 30, let file = capture.folder?.appendingPathComponent("watch.json") {
            try? FileManager.default.removeItem(at: file)
            try? FileManager.default.createDirectory(at: file, withIntermediateDirectories: false)
        }
        return .nobody
    }
    #expect(run.said.said.last == "Nothing was kept: the recording could not be saved.")
    #expect(rig.folders.sessions.isEmpty)
}

/// meet derives each guest's id, 32 hex digits. Anything else may be a guest's own words, which
/// would be saved with the call.
@Test(arguments: [
    "Gail Example", "0123456789abcdef0123456789abcde", "0123456789abcdef0123456789abcdef0",
    "0123456789abcdef0123456789abcdeg",
    // 30 characters in 32 bytes, the first a digit written full width.
    "\u{FF10}aaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
])
func `a guest listed under anything but meet's id records nothing`(pid: String) async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: pid)]) }
    await rig.watch(10)
    #expect(rig.capture.starts == 0)
}

@Test func `a guest's id may be written in either case`() async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: room, guests: [Guest(pid: alice.uppercased())]) }
    await rig.watch(10)
    #expect(rig.capture.starts == 1)
}

/// A first permission prompt keeps a capture from starting for as long as nobody answers it.
@Test func `a capture slow to start is no gap in a watched call`() async throws {
    let rig = try Rig()
    rig.capture.slow = 9
    rig.meet.script = { $0 < 40 ? .live(room: room) : .nobody }
    await rig.watch(60)
    #expect(rig.capture.starts == 1)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "ended", "kept": "all"]))
    #expect(!rig.transcriber.lengths.isEmpty)
}

@Test func `a sleep while capture starts is a gap in a watched call`() async throws {
    let rig = try Rig()
    rig.capture.sleeps = 100
    rig.meet.script = { _ in .live(room: room) }
    await rig.watch(140)
    #expect(await rig.meet.posted(["room": room, "state": "stopped", "reason": "unreachable", "kept": "none"]))
    #expect(rig.transcriber.lengths.isEmpty)
}

@Test func `a hand run whose capture slept as it started keeps nothing`() async throws {
    let rig = try Rig()
    rig.capture.sleeps = 100
    let run = await byHand(rig, Free(rig), press: 200) { _ in .nobody }
    #expect(run.said.everything.contains("the consent check could not be reached"))
    #expect(rig.transcriber.lengths.isEmpty)
}

/// meet makes each room's id, 20 of a to z and 2 to 7. It is saved with the call and sent back.
@Test(arguments: [
    "abcdefghijklmnopqrstu", "abcdefghijklmnopqrs", "ABCDEFGHIJKLMNOPQRST", "abcdefghijklmnopqrs1",
    "abcdefghijklmnopqr a", "*",
])
func `a room named by anything but meet's id records nothing`(named: String) async throws {
    let rig = try Rig()
    rig.meet.script = { _ in .live(room: named) }
    await rig.watch(10)
    #expect(rig.capture.starts == 0)
    #expect(rig.meet.posts.allSatisfy { $0["room"] == nil })
}
