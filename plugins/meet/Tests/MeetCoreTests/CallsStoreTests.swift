import Foundation
import Testing

@testable import MeetCore

@Suite struct CallsStoreTests {
    private func reader(_ store: FakeStore, now: @escaping @Sendable () -> Date = { Date() }) -> (NoteStoreReader, URL) {
        let work = FileManager.default.temporaryDirectory.appendingPathComponent("work-\(UUID().uuidString)")
        return (NoteStoreReader(container: store.root, work: work, now: now), work)
    }

    @Test func aRecordingInTheFolderIsFound() throws {
        let store = try FakeStore()
        let path = store.add(media: "MEDIA-1")
        let found = try reader(store).0.recordings()
        #expect(found.count == 1)
        #expect(found[0].mediaID == "MEDIA-1")
        #expect(found[0].duration == 61.5)
        #expect(found[0].created == Date(timeIntervalSince1970: 978_307_200 + 786_000_000))
        #expect(found[0].numbers == ["+64215550100", "+64215550123"])
        #expect(found[0].file.resolvingSymlinksInPath() == path.resolvingSymlinksInPath())
    }

    @Test func aNoteOutsideCallRecordingsIsNeverSelected() throws {
        let store = try FakeStore()
        store.add(media: "MEDIA-IN")
        store.add(media: "MEDIA-OUT", folder: 2)
        #expect(try reader(store).0.recordings().map(\.mediaID) == ["MEDIA-IN"])
    }

    @Test func aNoteInTheFolderWithNoTwoTrackAttachmentIsNotARecording() throws {
        let store = try FakeStore()
        store.add(media: "MEDIA-1", attachment: false)
        #expect(try reader(store).0.recordings().isEmpty)
    }

    @Test func aDeletedNoteIsSkipped() throws {
        let store = try FakeStore()
        store.add(media: "MEDIA-1", deleted: 1)
        #expect(try reader(store).0.recordings().isEmpty)
    }

    @Test func aMissingColumnThrowsSchemaChangedNamingIt() throws {
        let store = try FakeStore(omitting: "ZPARENTATTACHMENT")
        store.add(media: "MEDIA-1")
        #expect(throws: SchemaChanged(reason: "the Notes database has no column ZPARENTATTACHMENT")) { try reader(store).0.recordings() }
    }

    @Test func aMissingFolderThrowsSchemaChanged() throws {
        let store = try FakeStore(folder: "Memos")
        #expect(throws: SchemaChanged(reason: "the Notes database has no Call Recordings folder")) { try reader(store).0.recordings() }
    }

    @Test func theQueryNamesNoNoteTextColumn() {
        for column in ["ZTITLE1", "ZSNIPPET", "ZDATA", "ZTEXT"] { #expect(!recordingsQuery.contains(column)) }
    }

    @Test func theCopyIsRemovedAfterTheQuery() throws {
        let store = try FakeStore()
        store.add(media: "MEDIA-1")
        let (source, work) = reader(store)
        _ = try source.recordings()
        let left = try FileManager.default.contentsOfDirectory(atPath: work.appendingPathComponent("calls").path)
        #expect(left.isEmpty)
    }

    @Test func anIdleStoreHasTheSameFingerprintAndAWriteChangesIt() throws {
        let store = try FakeStore()
        store.add(media: "MEDIA-1")
        let source = reader(store).0
        let before = try source.fingerprint()
        #expect(try source.fingerprint() == before)
        store.add(media: "MEDIA-2")
        #expect(try source.fingerprint() != before)
    }

    @Test func aStaleCopyOlderThanTenMinutesIsSweptAndAFreshOneIsNot() throws {
        let store = try FakeStore()
        store.add(media: "MEDIA-1")
        let (source, work) = reader(store)
        let calls = work.appendingPathComponent("calls")
        let stale = calls.appendingPathComponent("copy-stale"), fresh = calls.appendingPathComponent("copy-fresh")
        for folder in [stale, fresh] { try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }
        try FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-700)], ofItemAtPath: stale.path)
        _ = try source.recordings()
        #expect(!FileManager.default.fileExists(atPath: stale.path))
        #expect(FileManager.default.fileExists(atPath: fresh.path))
    }

    @Test func aCorruptPageIsAnErrorNotAPartialList() throws {
        let store = try FakeStore()
        for i in 0..<300 { store.add(media: "MEDIA-\(i)") }
        store.exec("pragma wal_checkpoint(TRUNCATE)")
        let file = store.root.appendingPathComponent("NoteStore.sqlite")
        let handle = try FileHandle(forUpdating: file)
        let size = try handle.seekToEnd()
        try handle.seek(toOffset: size / 2)
        try handle.write(contentsOf: Data(repeating: 0xFF, count: 8192))
        try handle.close()
        #expect(throws: SchemaChanged.self) { try reader(store).0.recordings() }
    }
}
