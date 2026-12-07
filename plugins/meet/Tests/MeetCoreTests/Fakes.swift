import Foundation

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

    func status(_ line: String) {
        say(line)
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
    private(set) var starts = 0
    private(set) var stops = 0
    /// What `session.json` held when capture began and when it stopped.
    private(set) var atStart: Session?
    private(set) var atStop: Session?
    private(set) var folder: URL?

    struct NoDevice: LocalizedError {
        var errorDescription: String? { "no microphone here" }
    }

    func start(you: URL, them: URL, events send: @escaping @Sendable (CaptureEvent) -> Void) async throws {
        let folder = you.deletingLastPathComponent()
        let before = try? Session.read(folder)
        lock.withLock {
            starts += 1
            self.folder = folder
            atStart = before
        }
        if fails { throw NoDevice() }
        try Data("synthetic".utf8).write(to: you)
        try Data("synthetic".utf8).write(to: them)
        for event in events { send(event) }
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
    private(set) var finished: [Session] = []

    struct Failed: LocalizedError {
        var errorDescription: String? { "the transcriber stopped" }
    }

    func finish(_ folder: URL, _ session: Session) async throws -> URL {
        lock.withLock { finished.append(session) }
        if fails { throw Failed() }
        let note = URL(fileURLWithPath: session.notes).appendingPathComponent("note.md")
        try Data("note".utf8).write(to: note)
        return note
    }
}

/// Temporary notes and work folders, as brain gives them.
struct Folders {
    let root: URL
    let env: Env

    init() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("meet-tests-\(UUID().uuidString)")
        let notes = root.appendingPathComponent("notes")
        let work = root.appendingPathComponent("work")
        for folder in [notes, work] {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        }
        env = Env(notes: notes, work: work, me: "robin")
    }

    var sessions: [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: env.work.path)) ?? []).sorted()
    }

    /// A session left on disk, as a crash leaves one.
    @discardableResult
    func left(_ name: String, started: Date, notes: URL? = nil, with: [String] = []) throws -> URL {
        let folder = env.work.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let session = Session(started: started, consentAt: started, me: "robin", with: with, notes: (notes ?? env.notes).path)
        try session.save(folder)
        try Data("synthetic".utf8).write(to: folder.appendingPathComponent("you.caf"))
        return folder
    }
}

/// Scripted permissions: what the microphone says, what a test of system audio finds, and the panes
/// brain meet opened.
final class FakePermissions: @unchecked Sendable {
    private let lock = NSLock()
    private var _mic = MicStatus.authorized
    private var _verdict = Verdict.granted
    private var _tests = 0
    private var _opened: [Permission] = []
    private var _requests = 0
    /// What the microphone says once it has been asked.
    var answer = MicStatus.authorized
    var build = "build-1"
    /// The app macOS charges: "brain" under its own app, a terminal's name otherwise.
    var holder = "brain"

    var mic: MicStatus {
        get { lock.withLock { _mic } }
        set { lock.withLock { _mic = newValue } }
    }
    var verdict: Verdict {
        get { lock.withLock { _verdict } }
        set { lock.withLock { _verdict = newValue } }
    }
    var tests: Int { lock.withLock { _tests } }
    var requests: Int { lock.withLock { _requests } }
    var opened: [Permission] { lock.withLock { _opened } }

    var permissions: Permissions {
        Permissions(
            micStatus: { self.mic },
            requestMicrophone: {
                self.lock.withLock { self._requests += 1 }
                return self.answer
            },
            testSystemAudio: {
                self.lock.withLock { self._tests += 1 }
                return self.verdict
            },
            openPane: { permission in self.lock.withLock { self._opened.append(permission) } },
            holder: holder, build: build)
    }
}
