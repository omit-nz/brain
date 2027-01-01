import Foundation
import Testing

@testable import MeetCore

/// A clock a test moves by hand.
final class Clock: @unchecked Sendable {
    private let lock = NSLock()
    private var at = Date(timeIntervalSince1970: 1_796_000_000)
    func now() -> Date { lock.withLock { at } }
    func advance(_ seconds: TimeInterval) { lock.withLock { at += seconds } }
}

/// Scripted answers and keys, and every line brain meet put on the screen.
final class FakeTerminal: Terminal, @unchecked Sendable {
    private let lock = NSLock()
    private var answers: [String]
    private var lines: [String] = []
    private var statuses = 0
    private var continuation: AsyncStream<Key>.Continuation?
    let interactive: Bool
    /// Pressed as soon as brain meet listens.
    var key: Key?
    var onStatus: (@Sendable (String, FakeTerminal) -> Void)?

    init(_ answers: [String] = [], interactive: Bool = true, key: Key? = .stop) {
        self.answers = answers
        self.interactive = interactive
        self.key = key
    }

    var said: [String] { lock.withLock { lines } }
    var everything: String { said.joined(separator: "\n") }

    func say(_ line: String) { lock.withLock { lines.append(line) } }

    func ask(_ prompt: String) -> String? {
        lock.withLock {
            lines.append(prompt)
            return answers.isEmpty ? nil : answers.removeFirst()
        }
    }

    /// A step that never comes ends the run as a failure, not a hang.
    func status(_ line: String) {
        say(line)
        let count = lock.withLock {
            statuses += 1
            return statuses
        }
        guard count <= 1000 else {
            Issue.record("brain meet ticked 1000 times and the test never stopped it")
            press(.stop)
            return
        }
        onStatus?(line, self)
    }

    func keys() -> AsyncStream<Key> {
        let (stream, continuation) = AsyncStream<Key>.makeStream()
        lock.withLock { self.continuation = continuation }
        if let key { continuation.yield(key) }
        return stream
    }

    func press(_ key: Key) { _ = lock.withLock { continuation?.yield(key) } }

    func stopListening() { lock.withLock { continuation?.finish() } }
}

/// Writes small synthetic files in place of audio and sends the events a test names.
final class FakeCapture: Capture, @unchecked Sendable {
    private let lock = NSLock()
    var events: [CaptureEvent] = []
    var fails = false
    private var send: (@Sendable (CaptureEvent) -> Void)?
    private(set) var starts = 0
    private(set) var stops = 0
    /// What `session.json` held when capture began and when it stopped.
    private(set) var atStart: Session?
    private(set) var atStop: Session?
    private(set) var folder: URL?
    /// Whether the work folder was already out of backups when the first audio was about to be written.
    private(set) var excludedAtStart = false

    struct NoDevice: LocalizedError {
        var errorDescription: String? { "no microphone here" }
    }

    func start(you: URL, them: URL, events send: @escaping @Sendable (CaptureEvent) -> Void) async throws {
        let folder = you.deletingLastPathComponent()
        let before = try? Session.read(folder)
        let excluded = outOfBackups(folder.deletingLastPathComponent())
        lock.withLock {
            starts += 1
            self.folder = folder
            atStart = before
            excludedAtStart = excluded
        }
        if fails { throw NoDevice() }
        try Data("synthetic".utf8).write(to: you)
        try Data("synthetic".utf8).write(to: them)
        lock.withLock { self.send = send }
        for event in events { send(event) }
    }

    /// An event arriving after capture has begun.
    func emit(_ event: CaptureEvent) {
        lock.withLock { send }?(event)
    }

    func stop() async {
        let session = lock.withLock { folder }.flatMap { try? Session.read($0) }
        lock.withLock {
            stops += 1
            atStop = session
        }
    }
}

/// Writes a note in place of transcribing, or fails.
final class FakeFinisher: Finisher, @unchecked Sendable {
    private let lock = NSLock()
    var fails = false
    /// Run once the note is written, with the session's folder.
    var afterNote: (@Sendable (URL) throws -> Void)?
    private(set) var finished: [Session] = []

    struct Failed: LocalizedError {
        var errorDescription: String? { "the transcriber stopped" }
    }

    func finish(_ folder: URL, _ session: Session) async throws -> URL {
        lock.withLock { finished.append(session) }
        if fails { throw Failed() }
        let note = URL(fileURLWithPath: session.notes).appendingPathComponent("note.md")
        try Data("note".utf8).write(to: note)
        try afterNote?(folder)
        return note
    }
}

/// The sticky mark Time Machine reads, looked for on the folder itself.
func outOfBackups(_ folder: URL) -> Bool {
    getxattr(folder.path, "com.apple.metadata:com_apple_backup_excludeItem", nil, 0, 0, 0) > 0
}

/// Takes away, or gives back, the right to change what is in a folder.
func setWritable(_ folder: URL, _ writable: Bool) throws {
    try FileManager.default.setAttributes([.posixPermissions: writable ? 0o700 : 0o500], ofItemAtPath: folder.path)
}

/// Temporary notes and work folders, as brain gives them.
struct Folders {
    let root: URL
    let env: Env

    init() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("meet-tests-\(UUID().uuidString)")
        let notes = root.appendingPathComponent("notes")
        let work = root.appendingPathComponent("work")
        let temp = root.appendingPathComponent("temp")
        for folder in [notes, work, temp] {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        }
        env = Env(notes: notes, work: work, me: "riley", temp: temp)
    }

    var sessions: [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: env.work.path)) ?? []).sorted()
    }

    /// A session left on disk, as a crash leaves one.
    @discardableResult
    func left(_ name: String, started: Date, notes: URL? = nil, with: [String] = []) throws -> URL {
        let folder = env.work.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let session = Session(started: started, consentAt: started, me: "riley", with: with, notes: (notes ?? env.notes).path)
        try session.save(folder)
        try Data("synthetic".utf8).write(to: folder.appendingPathComponent("you.caf"))
        return folder
    }
}
