import Foundation

/// What the people store says about one number: whether it is the user's own, who it is, and what they allow.
public struct PersonAnswer: Equatable, Sendable {
    public let isSelf: Bool
    public let found: Bool
    public let name: String?
    public let recordAllowed: Bool
    public let aiAllowed: Bool

    public init(isSelf: Bool = false, found: Bool = true, name: String? = nil, recordAllowed: Bool = true, aiAllowed: Bool = true) {
        self.isSelf = isSelf
        self.found = found
        self.name = name
        self.recordAllowed = recordAllowed
        self.aiAllowed = aiAllowed
    }
}

public protocol People: Sendable {
    /// One answer per number, in order. Throws when the store cannot be read, which is never an answer.
    func answer(_ numbers: [String]) async throws -> [PersonAnswer]
}

public enum CallState: Codable, Equatable, Sendable {
    case waiting(String, since: Date)
    /// `far` is every number but the user's own, so the twin note of a call with none, or several, is found too.
    case written(path: String, far: [String], started: Date, seconds: TimeInterval)
    case duplicate
    case declined
    case unreadable(String)

    var settled: Bool {
        if case .waiting = self { return false }
        return true
    }
}

/// One pass over the calls Notes holds: each recording ends as a note, or waits, or is set aside, exactly once.
public struct CallsPass: Sendable {
    let source: NotesSource
    let splitter: TrackSplitter
    let transcriber: Transcriber
    let people: People
    let work: URL
    let readable: URL
    let held: URL
    let aiEnabled: Bool
    let me: String
    let timeZone: TimeZone
    let now: @Sendable () -> Date
    /// Names brain's and macOS's versions: a changed format is tried again when either changes.
    let version: String

    public init(
        source: NotesSource, splitter: TrackSplitter, transcriber: Transcriber, people: People, work: URL, readable: URL, held: URL,
        aiEnabled: Bool, me: String, timeZone: TimeZone = .current, version: String = "", now: @escaping @Sendable () -> Date = { Date() }
    ) {
        self.source = source
        self.splitter = splitter
        self.transcriber = transcriber
        self.people = people
        self.work = work
        self.readable = readable
        self.held = held
        self.aiEnabled = aiEnabled
        self.me = me
        self.timeZone = timeZone
        self.now = now
        self.version = version
    }

    var calls: URL { work.appendingPathComponent("calls") }

    /// The calls whose state this pass changed, by call id. A person running it by hand asks to try a changed format again;
    /// a poll does not. Throws what is not a changed format, such as a refusal to read the Notes folder, which is the
    /// person's to fix.
    public func run(retryBroken: Bool = false) async throws -> [String: CallState] {
        if let broken = callsBroken(work: work) {
            guard broken.version != version || retryBroken else { return [:] }
            try? FileManager.default.removeItem(at: brokenFile(work))
            // Tried again by hand on the same build, one more failure of the same reason is the third.
            if broken.version == version { writeTrouble(Trouble(reason: broken.reason, count: 2)) }
        }
        let fingerprint = try? source.fingerprint()
        if let fingerprint, fingerprint == (try? String(contentsOf: fingerprintFile, encoding: .utf8)), !hasWaiting { return [:] }
        let recordings: [Recording]
        do {
            recordings = try source.recordings()
        } catch let changed as SchemaChanged {
            noteTrouble(changed.reason)
            return [:]
        }
        try? FileManager.default.removeItem(at: troubleFile)
        var changed: [String: CallState] = [:]
        for recording in recordings {
            let id = callID(mediaID: recording.mediaID)
            let before = state(id)
            if let after = await handle(recording, id: id), after != before { changed[id] = after }
        }
        if let fingerprint { try? Data(fingerprint.utf8).write(to: fingerprintFile) }
        return changed
    }

    private var fingerprintFile: URL { calls.appendingPathComponent("last-fingerprint") }
    private var troubleFile: URL { calls.appendingPathComponent("trouble.json") }

    private var hasWaiting: Bool {
        for name in (try? FileManager.default.contentsOfDirectory(atPath: calls.path)) ?? [] {
            if case .waiting? = state(name) { return true }
        }
        return false
    }

    private func writeTrouble(_ trouble: Trouble) {
        try? FileManager.default.createDirectory(at: calls, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try? JSONEncoder().encode(trouble).write(to: troubleFile, options: .atomic)
    }

    /// A copy can be torn, so one failure is not a changed format: the same reason on three passes in a row is.
    private func noteTrouble(_ reason: String) {
        var trouble = (try? JSONDecoder().decode(Trouble.self, from: Data(contentsOf: troubleFile))) ?? Trouble(reason: reason, count: 0)
        trouble = trouble.reason == reason ? Trouble(reason: reason, count: trouble.count + 1) : Trouble(reason: reason, count: 1)
        if trouble.count >= 3 {
            try? JSONEncoder().encode(BrokenCalls(reason: reason, version: version)).write(to: brokenFile(work), options: .atomic)
            try? FileManager.default.removeItem(at: troubleFile)
        } else {
            writeTrouble(trouble)
        }
    }

    private func stateFile(_ id: String) -> URL { calls.appendingPathComponent(id).appendingPathComponent("state.json") }

    func state(_ id: String) -> CallState? {
        try? JSONDecoder().decode(CallState.self, from: Data(contentsOf: stateFile(id)))
    }

    private func save(_ state: CallState, _ id: String) {
        let url = stateFile(id)
        try? JSONEncoder().encode(state).write(to: url, options: .atomic)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    /// Settles a call: its audio goes, its state stays.
    private func end(_ state: CallState, _ id: String) -> CallState {
        for name in ["call.mov", "you.caf", "them.caf"] {
            try? FileManager.default.removeItem(at: calls.appendingPathComponent(id).appendingPathComponent(name))
        }
        save(state, id)
        return state
    }

    private func wait(_ reason: String, _ id: String, since: Date) -> CallState {
        let state = CallState.waiting(reason, since: since)
        save(state, id)
        return state
    }

    private func handle(_ recording: Recording, id: String) async -> CallState? {
        let dir = calls.appendingPathComponent(id)
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        } catch { return nil }
        guard let lock = FileLock(dir) else { return nil }
        defer { withExtendedLifetime(lock) {} }
        let before = state(id)
        if let before, before.settled { return nil }
        let since: Date
        if case .waiting(_, let first)? = before { since = first } else { since = now() }
        if now().timeIntervalSince(since) > 7 * 86400 { return end(.unreadable("waited seven days"), id) }

        guard let answers = try? await people.answer(recording.numbers), answers.count == recording.numbers.count else {
            return wait("consent unreadable", id, since: since)
        }
        let far = zip(recording.numbers, answers).filter { !$0.1.isSelf }
        if let existing = existingCall(id, in: [readable, held]) {
            return end(.written(path: existing.path, far: far.map(\.0), started: recording.created, seconds: recording.duration), id)
        }
        if far.contains(where: { !$0.1.recordAllowed }) { return end(.declined, id) }
        let resolved = far.count == 1 ? far[0] : nil
        if isDuplicate(of: recording, far: far.map(\.0), id: id) { return end(.duplicate, id) }

        // Notes may rewrite the file as it syncs, so every pass reads it again.
        let copy = dir.appendingPathComponent("call.mov")
        try? FileManager.default.removeItem(at: copy)
        guard (try? FileManager.default.copyItem(at: recording.file, to: copy)) != nil else {
            return wait("the recording is not on this Mac yet", id, since: since)
        }
        let old = now().timeIntervalSince(recording.created) > 86400
        guard let infos = try? await splitter.split(copy, into: dir) else {
            return old ? end(.unreadable("the recording would not open"), id) : wait("the recording would not open yet", id, since: since)
        }
        guard infos.count == 2 else { return end(.unreadable("the recording has \(infos.count) audio tracks, not two"), id) }
        let longest = infos.map(\.seconds).max() ?? 0
        if abs(infos[0].seconds - infos[1].seconds) > 2 || (recording.duration > 0 && abs(longest - recording.duration) > 2) {
            return end(.unreadable("the two tracks disagree about how long the call was"), id)
        }
        if !heard(infos.map(\.peak)) {
            return old ? end(.unreadable("silent"), id) : wait("still syncing", id, since: since)
        }

        let name = resolved.flatMap { $0.1.aiAllowed ? $0.1.name : nil }
        let label = name ?? resolved?.0 ?? "Caller"
        var yours: [Heard] = [], theirs: [Heard] = []
        let english = Locale(identifier: "en_NZ")
        do {
            yours = try await transcriber.transcribe(dir.appendingPathComponent("you.caf"), locale: english)
            theirs = try await transcriber.transcribe(dir.appendingPathComponent("them.caf"), locale: english)
        } catch {
            return wait("transcription failed: \(error.localizedDescription)", id, since: since)
        }
        let said = lines(you: yours, youOffset: 0, them: theirs, turns: [], themOffset: 0, me: me, with: [label])
        let isHeld = !(resolved?.1.found == true && resolved?.1.aiAllowed == true && aiEnabled)
        let facts = CallFacts(
            id8: id, started: recording.created, minutes: Int((longest / 60).rounded()), number: resolved?.0,
            with: name.map { [$0] } ?? [])
        let text = callNote(facts, lines: said, timeZone: timeZone)
        let folder = isHeld ? held : readable
        let written = { (path: String) in CallState.written(path: path, far: far.map(\.0), started: recording.created, seconds: longest) }
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            let url = try publishCall(text, name: callName(started: recording.created, id8: id, timeZone: timeZone), into: folder)
            return end(written(url.path), id)
        } catch is NoteExists {
            return end(written(existingCall(id, in: [readable, held])?.path ?? ""), id)
        } catch is CannotPublishWhole {
            return wait("this folder cannot publish a note whole", id, since: since)
        } catch {
            return wait("the note could not be written: \(error.localizedDescription)", id, since: since)
        }
    }

    /// Notes makes two notes for one call, one at its start and one at its end: the same far end, as long to within
    /// two seconds, stamped within two minutes of each other or of each other's end, is the one call.
    private func isDuplicate(of recording: Recording, far: [String], id: String) -> Bool {
        for name in (try? FileManager.default.contentsOfDirectory(atPath: calls.path)) ?? [] where name != id && !name.hasPrefix("copy-") {
            guard case .written(_, let other, let started, let seconds)? = state(name), other == far else { continue }
            let apart = abs(started.timeIntervalSince(recording.created))
            if abs(seconds - recording.duration) < 2 && (apart < 120 || abs(apart - seconds) < 120) { return true }
        }
        return false
    }
}

private struct Trouble: Codable {
    var reason: String
    var count: Int
}

/// Why calls can no longer be read.
public struct BrokenCalls: Codable, Equatable, Sendable {
    public let reason: String
    public let version: String

    /// The sentence the person is told.
    public var message: String {
        "brain cannot read call recordings on this Mac any more. Nothing was written. Reason: \(reason)."
    }
}

func brokenFile(_ work: URL) -> URL { work.appendingPathComponent("calls").appendingPathComponent("broken.json") }

public func callsBroken(work: URL) -> BrokenCalls? {
    try? JSONDecoder().decode(BrokenCalls.self, from: Data(contentsOf: brokenFile(work)))
}

/// What the last pass could not read and has not yet given up on.
public func callsTrouble(work: URL) -> String? {
    (try? JSONDecoder().decode(Trouble.self, from: Data(contentsOf: work.appendingPathComponent("calls").appendingPathComponent("trouble.json"))))?.reason
}
