import Foundation
import SQLite3

/// One call the iPhone recorded, as Notes lists it.
public struct Recording: Equatable, Sendable {
    /// The media row's identifier: the same before and after the recording finishes syncing.
    public let mediaID: String
    public let created: Date
    public let duration: TimeInterval
    public let file: URL
    /// Every phone number in the attachment, the user's own included.
    public let numbers: [String]

    public init(mediaID: String, created: Date, duration: TimeInterval, file: URL, numbers: [String]) {
        self.mediaID = mediaID
        self.created = created
        self.duration = duration
        self.file = file
        self.numbers = numbers
    }
}

/// Apple changed what the reader depends on.
public struct SchemaChanged: Error, Equatable, Sendable {
    public let reason: String

    public init(reason: String) { self.reason = reason }
}

public protocol NotesSource: Sendable {
    /// Changes when Notes wrote anything, so an idle store is never copied.
    func fingerprint() throws -> String
    func recordings() throws -> [Recording]
}

/// The columns the query names. Notes does not document them, so a missing one is said, not guessed.
let requiredColumns = [
    "Z_PK", "ZTITLE2", "ZFOLDER", "ZNOTE", "ZMEDIA", "ZPARENTATTACHMENT", "ZTYPEUTI", "ZIDENTIFIER",
    "ZGENERATION1", "ZFILENAME", "ZDURATION", "ZCREATIONDATE3", "ZMARKEDFORDELETION", "ZMERGEABLEDATA1",
]

let folderName = "Call Recordings"

/// One join, from a note in the Call Recordings folder to its two-track attachment and media row. It
/// selects nothing of a note's text or title, and no note outside the folder.
let recordingsQuery = """
    select frag.ZDURATION, n.ZCREATIONDATE3, m.ZIDENTIFIER, m.ZGENERATION1, m.ZFILENAME, parent.ZMERGEABLEDATA1
    from ZICCLOUDSYNCINGOBJECT frag
    join ZICCLOUDSYNCINGOBJECT parent on parent.Z_PK = frag.ZPARENTATTACHMENT
    join ZICCLOUDSYNCINGOBJECT n on n.Z_PK = frag.ZNOTE
    join ZICCLOUDSYNCINGOBJECT folder on folder.Z_PK = n.ZFOLDER
    join ZICCLOUDSYNCINGOBJECT m on m.Z_PK = frag.ZMEDIA
    where frag.ZTYPEUTI = 'public.mpeg-4-audio' and parent.ZTYPEUTI = 'com.apple.m4a-audio'
      and folder.ZTITLE2 = '\(folderName)' and n.ZMARKEDFORDELETION is not 1
    order by n.ZCREATIONDATE3, frag.Z_PK
    """

private let appleEpoch = Date(timeIntervalSince1970: 978_307_200)

/// Reads recorded calls from a short-lived copy of the Notes database, never from the file Notes holds open.
public struct NoteStoreReader: NotesSource {
    private let container: URL
    private let work: URL
    private let now: @Sendable () -> Date

    public init(container: URL, work: URL, now: @escaping @Sendable () -> Date = { Date() }) {
        self.container = container
        self.work = work
        self.now = now
    }

    private var store: URL { container.appendingPathComponent("NoteStore.sqlite") }
    private var log: URL { container.appendingPathComponent("NoteStore.sqlite-wal") }

    public func fingerprint() throws -> String {
        try [store, log].map { url -> String in
            guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path) else { return "none" }
            let size = (attributes[.size] as? Int) ?? 0
            let modified = (attributes[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
            return "\(size)-\(modified)"
        }.joined(separator: "|")
    }

    public func recordings() throws -> [Recording] {
        let calls = work.appendingPathComponent("calls")
        sweepCopies(in: calls, now: now())
        let copy = calls.appendingPathComponent("copy-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: copy, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: copy) }
        for source in [store, log] where FileManager.default.fileExists(atPath: source.path) {
            try FileManager.default.copyItem(at: source, to: copy.appendingPathComponent(source.lastPathComponent))
        }
        return try query(copy.appendingPathComponent("NoteStore.sqlite"))
    }

    private func query(_ database: URL) throws -> [Recording] {
        var db: OpaquePointer?
        guard sqlite3_open_v2(database.path, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK else {
            sqlite3_close(db)
            throw SchemaChanged(reason: "the copy of the Notes database would not open")
        }
        defer { sqlite3_close(db) }
        try check(db)
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(db, recordingsQuery, -1, &statement, nil) == SQLITE_OK else {
            throw SchemaChanged(reason: "the Notes query no longer runs: \(String(cString: sqlite3_errmsg(db)))")
        }
        defer { sqlite3_finalize(statement) }
        var found: [Recording] = []
        var step = sqlite3_step(statement)
        while step == SQLITE_ROW {
            defer { step = sqlite3_step(statement) }
            let text = { (column: Int32) in sqlite3_column_text(statement, column).map { String(cString: $0) } }
            guard let mediaID = text(2), let generation = text(3), let filename = text(4) else { continue }
            let blob = sqlite3_column_blob(statement, 5).map { Data(bytes: $0, count: Int(sqlite3_column_bytes(statement, 5))) } ?? Data()
            found.append(
                Recording(
                    mediaID: mediaID, created: appleEpoch.addingTimeInterval(sqlite3_column_double(statement, 1)),
                    duration: sqlite3_column_double(statement, 0),
                    file: mediaFile(id: mediaID, generation: generation, name: filename),
                    numbers: numbers(in: blob)))
        }
        // A page that cannot be read ends the rows early, which is not the same as no more calls.
        guard step == SQLITE_DONE else { throw SchemaChanged(reason: "reading the Notes rows failed: \(String(cString: sqlite3_errmsg(db)))") }
        return found
    }

    /// Every column the query names must exist, or the whole format is not what this was written for.
    private func check(_ db: OpaquePointer?) throws {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(db, "pragma table_info(ZICCLOUDSYNCINGOBJECT)", -1, &statement, nil) == SQLITE_OK else {
            throw SchemaChanged(reason: "the Notes database has no ZICCLOUDSYNCINGOBJECT table")
        }
        defer { sqlite3_finalize(statement) }
        var have = Set<String>()
        while sqlite3_step(statement) == SQLITE_ROW { have.insert(String(cString: sqlite3_column_text(statement, 1))) }
        if have.isEmpty { throw SchemaChanged(reason: "the Notes database has no ZICCLOUDSYNCINGOBJECT table") }
        if let missing = requiredColumns.first(where: { !have.contains($0) }) {
            throw SchemaChanged(reason: "the Notes database has no column \(missing)")
        }
        var folders: OpaquePointer?
        sqlite3_prepare_v2(db, "select count(*) from ZICCLOUDSYNCINGOBJECT where ZTITLE2 = '\(folderName)'", -1, &folders, nil)
        defer { sqlite3_finalize(folders) }
        guard sqlite3_step(folders) == SQLITE_ROW else {
            throw SchemaChanged(reason: "reading the Notes rows failed: \(String(cString: sqlite3_errmsg(db)))")
        }
        guard sqlite3_column_int(folders, 0) > 0 else { throw SchemaChanged(reason: "the Notes database has no \(folderName) folder") }
    }

    private func mediaFile(id: String, generation: String, name: String) -> URL {
        let accounts = container.appendingPathComponent("Accounts")
        let names = (try? FileManager.default.contentsOfDirectory(atPath: accounts.path)) ?? []
        for account in names.sorted() {
            let file = accounts.appendingPathComponent(account).appendingPathComponent("Media").appendingPathComponent(id)
                .appendingPathComponent(generation).appendingPathComponent(name)
            if FileManager.default.fileExists(atPath: file.path) { return file }
        }
        return accounts.appendingPathComponent("none").appendingPathComponent("Media").appendingPathComponent(id).appendingPathComponent(name)
    }
}

/// `+` and 10 to 15 digits, in the order the attachment holds them, once each.
func numbers(in data: Data) -> [String] {
    let text = String(decoding: data, as: UTF8.self)
    guard let pattern = try? NSRegularExpression(pattern: "\\+[0-9]{10,15}") else { return [] }
    var seen: [String] = []
    for match in pattern.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
        let number = String(text[Range(match.range, in: text)!])
        if !seen.contains(number) { seen.append(number) }
    }
    return seen
}

/// Removes a copy a pass was cut off before it could. A folder under ten minutes old may be in use.
func sweepCopies(in calls: URL, now: Date) {
    for name in (try? FileManager.default.contentsOfDirectory(atPath: calls.path)) ?? [] where name.hasPrefix("copy-") {
        let folder = calls.appendingPathComponent(name)
        let modified = (try? FileManager.default.attributesOfItem(atPath: folder.path))?[.modificationDate] as? Date
        if let modified, now.timeIntervalSince(modified) > 600 { try? FileManager.default.removeItem(at: folder) }
    }
}

/// Whether this process may read Notes: the first 16 bytes of its database, which is the file's header and no note.
/// Listing the folder is not the test, since it may pass without the grant.
public func readsNotesHeader(_ container: URL) -> Bool {
    guard let handle = try? FileHandle(forReadingFrom: container.appendingPathComponent("NoteStore.sqlite")) else { return false }
    defer { try? handle.close() }
    return (try? handle.read(upToCount: 16)).map { $0 == Data("SQLite format 3\0".utf8) } ?? false
}

/// Where Notes keeps its database.
public let notesContainer = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Group Containers/group.com.apple.notes")
