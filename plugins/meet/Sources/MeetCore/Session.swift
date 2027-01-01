import Foundation

/// The folders and name brain gives `brain meet`.
public struct Env: Sendable {
    public let notes: URL
    public let work: URL
    public let me: String
    /// Where the diariser puts its copy of a call.
    public let temp: URL

    public init(notes: URL, work: URL, me: String, temp: URL = FileManager.default.temporaryDirectory) {
        self.notes = notes
        self.work = work
        self.me = me
        self.temp = temp
    }

    public static func from(_ variables: [String: String]) -> Env? {
        guard let notes = variables["BRAIN_NOTES"], let work = variables["BRAIN_WORK"], let me = variables["BRAIN_ME"] else { return nil }
        return Env(notes: URL(fileURLWithPath: notes), work: URL(fileURLWithPath: work), me: me)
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
    /// The sides that never made a sound above the noise of an open input. Nil before the call ends.
    public var unheard: [Side]?
    /// Set once the note is on disk. The sound stays until it expires or is dropped.
    public var writtenUp: Bool?

    public init(started: Date, consentAt: Date, me: String, with: [String], notes: String) {
        self.started = started
        self.consentAt = consentAt
        self.me = me
        self.with = with
        self.notes = notes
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
public final class FileLock {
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

/// Sessions with no note yet that nothing is working on, oldest first.
public func unfinished(in work: URL) -> [URL] {
    recordings(in: work).filter { (try? Session.read($0))?.writtenUp != true }
}

/// Every session on disk that nothing is working on, written up or not, oldest first.
public func recordings(in work: URL) -> [URL] {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: work.path)) ?? []
    return names.sorted().map { work.appendingPathComponent($0) }.filter { folder in
        FileManager.default.fileExists(atPath: folder.appendingPathComponent(Session.file).path) && FileLock(folder) != nil
    }
}

/// Every run deletes sound past its seven days, as the words said after a call promise. A command
/// leaves a call with no note yet, since `retry` is how that one is saved. A bare `brain meet` has
/// none and does this inside `record`, which deletes that call too.
public func expire(before arguments: [String], _ env: Env, now: Date, terminal: Terminal) {
    if !arguments.isEmpty { expire(env, now: now, terminal: terminal, writtenOnly: true) }
}

/// Removes the audio of a call once it is seven days old.
func expire(_ env: Env, now: Date, terminal: Terminal, writtenOnly: Bool = false) {
    // One written to within the hour may belong to a write-up that is running.
    clearDiariserCopies(env.temp, before: now - 3600)
    let spared = writtenOnly ? Set(unfinished(in: env.work)) : []
    for folder in recordings(in: env.work) where !spared.contains(folder) {
        // A session that cannot be read still ages, by its folder.
        let started = (try? Session.read(folder))?.started
            ?? (try? FileManager.default.attributesOfItem(atPath: folder.path))?[.creationDate] as? Date
        if let started, now.timeIntervalSince(started) > 7 * 86400 {
            do {
                try FileManager.default.removeItem(at: folder)
            } catch {
                terminal.say("brain meet could not delete a recording older than seven days: \(error.localizedDescription)")
            }
        }
    }
}

/// The diariser works from its own copy of a call and removes it when it returns. A run killed in
/// between leaves the copy behind.
func clearDiariserCopies(_ temp: URL, before: Date) {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: temp.path)) ?? []
    for name in names where name.hasPrefix("fluidaudio-streaming-") && name.hasSuffix(".raw") {
        let copy = temp.appendingPathComponent(name)
        let written = (try? FileManager.default.attributesOfItem(atPath: copy.path))?[.modificationDate] as? Date
        if let written, written < before {
            try? FileManager.default.removeItem(at: copy)
        }
    }
}
