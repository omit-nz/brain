import Foundation

/// The folders and name brain gives `brain meet`.
public struct Env: Sendable {
    public let notes: URL
    public let work: URL
    public let me: String
    /// Where a held call's note goes, which nothing reads.
    public var held: URL?
    /// The consent source's base URL and its token file, as config names them.
    public var watchURL: String?
    public var tokenFile: String?
    /// brain itself, and whether it says it has the `people` commands.
    public var brain: String?
    public var people = false

    public init(notes: URL, work: URL, me: String) {
        self.notes = notes
        self.work = work
        self.me = me
    }

    public static func from(_ variables: [String: String]) -> Env? {
        guard let notes = variables["BRAIN_NOTES"], let work = variables["BRAIN_WORK"], let me = variables["BRAIN_ME"] else { return nil }
        var env = Env(notes: URL(fileURLWithPath: notes), work: URL(fileURLWithPath: work), me: me)
        env.held = variables["BRAIN_HELD"].map { URL(fileURLWithPath: $0) }
        env.watchURL = variables["BRAIN_WATCH_URL"]
        env.tokenFile = variables["BRAIN_WATCH_TOKEN_FILE"]
        env.brain = variables["BRAIN_BIN"]
        env.people = variables["BRAIN_PEOPLE"] == "1"
        return env
    }
}

/// One recording, from the consent to its note, kept beside its audio.
public struct Session: Codable, Sendable {
    public var started: Date
    public var consentAt: Date
    public var me: String
    public var with: [String]
    /// The notes folder brain chose for this call. Its note goes nowhere else.
    public var notes: String
    public var youOffset: Double?
    public var themOffset: Double?
    public var ended: Date?
    /// What the consent source has vouched for, when it limits the call.
    public var watched: Watched?

    /// How far the audio may be kept, when that is not all of it.
    var keepUntil: Date? { watched?.keepUntil }

    /// The history of a meet call, which a call recorded by hand is not.
    var meetCall: Watched? { watched?.room == nil ? nil : watched }
    /// The sides that never made a sound above the noise of an open input. Nil before the call ends.
    public var unheard: [Side]?

    public init(started: Date, consentAt: Date, me: String, with: [String], notes: String) {
        self.started = started
        self.consentAt = consentAt
        self.me = me
        self.with = with
        self.notes = notes
    }

    /// Takes what the call has vouched for. A held call's note moves to `held`, and never back.
    public mutating func vouch(_ watched: Watched, held: URL) {
        self.watched = watched
        if watched.hold { notes = held.path }
    }

    private static let whole = "session.json"
    /// A session that may not all be kept has its own name: a released brain meet knows sessions by
    /// the other one, and would write up whatever it found there uncut.
    private static let limited = "watch.json"

    /// The session's file in `folder`, when there is one.
    static func file(in folder: URL) -> URL? {
        [limited, whole].map(folder.appendingPathComponent).first { FileManager.default.fileExists(atPath: $0.path) }
    }

    static func isLimited(_ folder: URL) -> Bool {
        file(in: folder)?.lastPathComponent == limited
    }

    public static func read(_ folder: URL) throws -> Session {
        try JSONDecoder().decode(Session.self, from: Data(contentsOf: file(in: folder) ?? folder.appendingPathComponent(whole)))
    }

    public func save(_ folder: URL) throws {
        let url = folder.appendingPathComponent(keepUntil == nil ? Self.whole : Self.limited)
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        // A call cut short midway leaves nothing under the name it began with.
        let before = folder.appendingPathComponent(Self.whole)
        if keepUntil != nil && FileManager.default.fileExists(atPath: before.path) { try FileManager.default.removeItem(at: before) }
    }
}

/// Held while a session is recorded or written up, so no other run touches it. The system frees it
/// when the process ends, however it ends.
public final class FileLock: Sendable {
    private let descriptor: Int32

    public init?(_ folder: URL) {
        // Closed in any program started while it is held, which may outlive a kill of this one.
        let descriptor = open(folder.appendingPathComponent("lock").path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
        if descriptor < 0 { return nil }
        if flock(descriptor, LOCK_EX | LOCK_NB) != 0 {
            close(descriptor)
            return nil
        }
        self.descriptor = descriptor
    }

    /// Unlocked, not only closed: a program being started holds a copy of the descriptor until it is
    /// running, and the lock would live as long as the copy.
    deinit {
        flock(descriptor, LOCK_UN)
        close(descriptor)
    }

    /// Whether anyone holds the lock on `folder`, asked without taking it: a lock taken to look turns
    /// away whoever wants it at that moment. What cannot be asked counts as held.
    static func held(_ folder: URL) -> Bool {
        let descriptor = open(folder.appendingPathComponent("lock").path, O_RDONLY)
        if descriptor < 0 { return errno != ENOENT }
        defer { close(descriptor) }
        var query = Darwin.flock()
        query.l_type = Int16(F_WRLCK)
        query.l_whence = Int16(SEEK_SET)
        return fcntl(descriptor, F_GETLK, &query) != 0 || query.l_type != Int16(F_UNLCK)
    }
}

private func recordingFolder(in work: URL) -> URL {
    work.appendingPathComponent("recording")
}

/// Whether someone is recording a call in `work`.
func recordingHeld(in work: URL) -> Bool {
    FileLock.held(recordingFolder(in: work))
}

/// A lock on a folder of `work`'s own, made when it is first asked for.
private func lock(_ folder: URL) -> FileLock? {
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    return FileLock(folder)
}

/// Held by whoever is recording a call in `work`, one at a time.
public func recordingLock(in work: URL) -> FileLock? {
    lock(recordingFolder(in: work))
}

/// Held by the one `brain meet watch` of `work`, for as long as it runs.
func watchingLock(in work: URL) -> FileLock? {
    lock(work.appendingPathComponent("watching"))
}

private func folders(in work: URL) -> [URL] {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: work.path)) ?? []
    return names.sorted().map { work.appendingPathComponent($0) }
}

/// Sessions left on disk that nothing is working on, oldest first.
public func unfinished(in work: URL) -> [URL] {
    folders(in: work).filter { Session.file(in: $0) != nil && !FileLock.held($0) }
}

/// Whether a meet call is being recorded or written up.
func meetCallHeld(in work: URL) -> Bool {
    folders(in: work).contains { (try? Session.read($0))?.meetCall != nil && FileLock.held($0) }
}

/// Removes audio of a call that was never written up once it is seven days old.
public func expire(in work: URL, now: Date) {
    for folder in unfinished(in: work) {
        // A session that cannot be read still ages, by its folder.
        let started = (try? Session.read(folder))?.started
            ?? (try? FileManager.default.attributesOfItem(atPath: folder.path))?[.creationDate] as? Date
        if let started, now.timeIntervalSince(started) > 7 * 86400, let lock = FileLock(folder) {
            try? FileManager.default.removeItem(at: folder)
            withExtendedLifetime(lock) {}
        }
    }
}
