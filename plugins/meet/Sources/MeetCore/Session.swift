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
    /// What a call `brain meet watch` recorded has vouched for. Nil on a call started by hand.
    public var watched: Watched?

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

    static let file = "session.json"

    public static func read(_ folder: URL) throws -> Session {
        try JSONDecoder().decode(Session.self, from: Data(contentsOf: folder.appendingPathComponent(file)))
    }

    public func save(_ folder: URL) throws {
        let url = folder.appendingPathComponent(Self.file)
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }
}

/// Held while a session is recorded or written up, so no other run touches it. The system frees it
/// when the process ends, however it ends.
public final class FileLock: Sendable {
    private let descriptor: Int32

    public init?(_ folder: URL) {
        let descriptor = open(folder.appendingPathComponent("lock").path, O_CREAT | O_RDWR, 0o600)
        if descriptor < 0 { return nil }
        if flock(descriptor, LOCK_EX | LOCK_NB) != 0 {
            close(descriptor)
            return nil
        }
        self.descriptor = descriptor
    }

    deinit { close(descriptor) }
}

/// Held by whoever is recording a call in `work`, one at a time.
public func recordingLock(in work: URL) -> FileLock? {
    let folder = work.appendingPathComponent("recording")
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    return FileLock(folder)
}

/// Sessions left on disk that nothing is working on, oldest first.
public func unfinished(in work: URL) -> [URL] {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: work.path)) ?? []
    return names.sorted().map { work.appendingPathComponent($0) }.filter { folder in
        FileManager.default.fileExists(atPath: folder.appendingPathComponent(Session.file).path) && FileLock(folder) != nil
    }
}

/// Removes audio of a call that was never written up once it is seven days old.
public func expire(in work: URL, now: Date) {
    for folder in unfinished(in: work) {
        // A session that cannot be read still ages, by its folder.
        let started = (try? Session.read(folder))?.started
            ?? (try? FileManager.default.attributesOfItem(atPath: folder.path))?[.creationDate] as? Date
        if let started, now.timeIntervalSince(started) > 7 * 86400 {
            try? FileManager.default.removeItem(at: folder)
        }
    }
}
