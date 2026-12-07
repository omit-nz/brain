import Foundation
import AVFoundation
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

/// A synthetic two-track call: a tone of the given level on each track, as the iPhone's file holds them.
/// `rightOnly` makes the first track stereo with sound only on its right channel.
func makeTwoTrackMovie(at url: URL, you: Float, them: Float, seconds: Double = 1, rightOnly: Bool = false) async throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tracks-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let composition = AVMutableComposition()
    for (index, level) in [you, them].enumerated() {
        let part = folder.appendingPathComponent("track\(index).m4a")
        let channels: AVAudioChannelCount = rightOnly && index == 0 ? 2 : 1
        let format = AVAudioFormat(standardFormatWithSampleRate: 44100, channels: channels)!
        let frames = AVAudioFrameCount(44100 * seconds)
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames)!
        buffer.frameLength = frames
        for i in 0..<Int(frames) {
            for channel in 0..<Int(channels) {
                buffer.floatChannelData![channel][i] = channels == 2 && channel == 0 ? 0 : level * sin(Float(i) * 0.05)
            }
        }
        // The file is finished when it is released, so it is written in a scope of its own.
        do {
            let file = try AVAudioFile(forWriting: part, settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 44100, AVNumberOfChannelsKey: Int(channels)])
            try file.write(from: buffer)
        }
        let asset = AVURLAsset(url: part)
        let source = try await asset.loadTracks(withMediaType: .audio)[0]
        let track = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)!
        try track.insertTimeRange(CMTimeRange(start: .zero, duration: try await asset.load(.duration)), of: source, at: .zero)
    }
    try? FileManager.default.removeItem(at: url)
    let export = AVAssetExportSession(asset: composition, presetName: AVAssetExportPresetPassthrough)!
    try await export.export(to: url, as: .mov)
}
