import Foundation
import SQLite3

@testable import MeetCore

/// A synthetic Notes store: the one table the reader queries, with the column names the published parsers use.
final class FakeStore {
    let root: URL
    private var db: OpaquePointer?
    private var next = 100

    init(omitting column: String? = nil, folder: String = "Call Recordings") throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("fake-notes-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        sqlite3_open(root.appendingPathComponent("NoteStore.sqlite").path, &db)
        exec("pragma journal_mode=wal")
        exec("pragma wal_autocheckpoint=0")
        let columns = [
            "Z_PK integer primary key", "ZTITLE1 varchar", "ZTITLE2 varchar", "ZFOLDER integer", "ZNOTE integer", "ZMEDIA integer",
            "ZPARENTATTACHMENT integer", "ZTYPEUTI varchar", "ZIDENTIFIER varchar", "ZGENERATION1 varchar", "ZFILENAME varchar",
            "ZDURATION float", "ZCREATIONDATE3 timestamp", "ZMARKEDFORDELETION integer", "ZMERGEABLEDATA1 blob",
        ].filter { column == nil || !$0.hasPrefix(column! + " ") }
        exec("create table ZICCLOUDSYNCINGOBJECT (\(columns.joined(separator: ", ")))")
        exec("insert into ZICCLOUDSYNCINGOBJECT (Z_PK, ZTITLE2) values (1, '\(folder)')")
        exec("insert into ZICCLOUDSYNCINGOBJECT (Z_PK, ZTITLE2) values (2, 'Shopping')")
    }

    deinit {
        sqlite3_close(db)
        try? FileManager.default.removeItem(at: root)
    }

    func exec(_ sql: String) { sqlite3_exec(db, sql, nil, nil, nil) }

    /// A note, its attachment, its media row and the two-track fragment. Returns the media file's path.
    @discardableResult
    func add(
        media: String, folder: Int = 1, created: Double = 786_000_000, duration: Double = 61.5, deleted: Int = 0,
        numbers: String = "+64215550100 +64215550123", attachment: Bool = true, file: Data? = Data([0])
    ) -> URL {
        let note = next, part = next + 1, parent = next + 2, mediaRow = next + 3
        next += 10
        exec("insert into ZICCLOUDSYNCINGOBJECT (Z_PK, ZTITLE1, ZFOLDER, ZCREATIONDATE3, ZMARKEDFORDELETION) values (\(note), 'a private title', \(folder), \(created), \(deleted))")
        let path = root.appendingPathComponent("Accounts/ACCOUNT-1/Media/\(media)/GEN-1/moments_12_03_14_05_00-audio.MOV")
        if attachment {
            exec("insert into ZICCLOUDSYNCINGOBJECT (Z_PK, ZTYPEUTI, ZNOTE, ZMERGEABLEDATA1) values (\(parent), 'com.apple.m4a-audio', \(note), X'\(Data(numbers.utf8).map { String(format: "%02x", $0) }.joined())')")
            exec("insert into ZICCLOUDSYNCINGOBJECT (Z_PK, ZIDENTIFIER, ZGENERATION1, ZFILENAME) values (\(mediaRow), '\(media)', 'GEN-1', 'moments_12_03_14_05_00-audio.MOV')")
            exec("insert into ZICCLOUDSYNCINGOBJECT (Z_PK, ZTYPEUTI, ZPARENTATTACHMENT, ZNOTE, ZMEDIA, ZDURATION) values (\(part), 'public.mpeg-4-audio', \(parent), \(note), \(mediaRow), \(duration))")
        }
        if let file {
            try? FileManager.default.createDirectory(at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? file.write(to: path)
        }
        return path
    }
}
