import AVFoundation
import Foundation
import Testing

@testable import MeetCore

/// A real track as brain-meet writes one, `seconds` long, each sample rising with its position so
/// a test can tell which part of it is left.
func writeAudio(_ url: URL, seconds: Double) throws {
    let settings: [String: Any] = [
        AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: TrackWriter.rate, AVNumberOfChannelsKey: 1,
        AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
    ]
    let file = try AVAudioFile(forWriting: url, settings: settings)
    let frames = AVAudioFrameCount((seconds * TrackWriter.rate).rounded())
    if frames > 0 {
        let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames)!
        buffer.frameLength = frames
        for i in 0..<Int(frames) { buffer.floatChannelData![0][i] = Float(i) / 200_000 }
        try file.write(from: buffer)
    }
    file.close()
}

/// The descriptor this process has `file` open by.
func descriptor(of file: URL) throws -> Int32 {
    // The system names a file by its real path.
    let real = try #require(realpath(file.path, nil))
    defer { free(real) }
    return try #require((0..<getdtablesize()).first { descriptor in
        var path = [CChar](repeating: 0, count: Int(MAXPATHLEN))
        return fcntl(descriptor, F_GETPATH, &path) == 0 && strcmp(path, real) == 0
    })
}

/// A clock a test moves by hand.
final class Clock: @unchecked Sendable {
    private let lock = NSLock()
    private var at = Date(timeIntervalSince1970: 1_796_000_000)
    func now() -> Date { lock.withLock { at } }
    func advance(_ seconds: TimeInterval) { lock.withLock { at += seconds } }
}

/// Waits for `done`, which something running on its own brings about. Only a hung run waits the
/// minute out.
@discardableResult
func until(_ done: @Sendable () -> Bool) async -> Bool {
    let latest = ContinuousClock.now + .seconds(60)
    while !done() && ContinuousClock.now < latest { try? await Task.sleep(for: .milliseconds(2)) }
    return done()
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

    /// Runs as brain meet begins to listen, with capture running.
    var listening: (@Sendable () -> Void)?

    func keys() -> AsyncStream<Key> {
        listening?()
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

    struct NoDevice: LocalizedError {
        var errorDescription: String? { "no microphone here" }
    }

    func start(you: URL, them: URL, events send: @escaping @Sendable (CaptureEvent) -> Void) async throws -> TimeInterval {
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
        lock.withLock { self.send = send }
        for event in events { send(event) }
        return 0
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
        var env = Env(notes: notes, work: work, me: "riley")
        env.held = root.appendingPathComponent("held")
        self.env = env
    }

    /// What is in the work folder besides the recording lock and what a watch remembers.
    var sessions: [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: env.work.path)) ?? [])
            .filter { !["recording", "watching", "watch-state.json"].contains($0) }.sorted()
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
