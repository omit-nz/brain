import AVFoundation
import Foundation

public protocol Transcriber: Sendable {
    func transcribe(_ audio: URL, locale: Locale) async throws -> [Heard]
}

/// Tells one track's voices apart. It is never told how many to find: a bound of one would put one
/// person's name on everyone.
public protocol Diariser: Sendable {
    func turns(_ audio: URL) async throws -> [Turn]
}

struct NotesFolderGone: LocalizedError {
    let folder: String
    var errorDescription: String? { "the folder this call's note belongs beside is gone (\(folder))" }
}

/// Transcribes a session's two tracks on this Mac and writes its note.
public struct Engines: Finisher {
    private let transcriber: Transcriber
    private let diariser: Diariser
    private let timeZone: TimeZone

    public init(transcriber: Transcriber, diariser: Diariser, timeZone: TimeZone = .current) {
        self.transcriber = transcriber
        self.diariser = diariser
        self.timeZone = timeZone
    }

    public func finish(_ folder: URL, _ session: Session) async throws -> URL {
        // Where the call was chosen to go, never where this run writes.
        let notes = URL(fileURLWithPath: session.notes)
        var isFolder: ObjCBool = false
        guard FileManager.default.fileExists(atPath: notes.deletingLastPathComponent().path, isDirectory: &isFolder), isFolder.boolValue else {
            throw NotesFolderGone(folder: notes.deletingLastPathComponent().path)
        }
        let you = folder.appendingPathComponent("you.caf")
        let them = folder.appendingPathComponent("them.caf")
        // The transcriber never returns from a track with no frames, so neither is asked about one.
        let yours = try hasAudio(you) ? try await transcriber.transcribe(you, locale: Locale(identifier: "en_NZ")) : []
        var theirs: [Heard] = []
        var turns: [Turn] = []
        if try hasAudio(them) {
            theirs = try await transcriber.transcribe(them, locale: Locale(identifier: "en_US"))
            turns = try await diariser.turns(them)
        }
        // A call that died has no end on record: its length is what its tracks hold.
        var session = session
        if session.ended == nil {
            let length = max(try seconds(you) + (session.youOffset ?? 0), try seconds(them) + (session.themOffset ?? 0))
            session.ended = session.started + length
        }
        // A call that died never recorded which sides it heard: the tracks say.
        if session.unheard == nil {
            session.unheard = [Side.you, .them].filter { side in
                !heard([peak(of: side == .you ? you : them)])
            }
        }
        // A side the transcriber wrote down was heard, however quiet its track.
        session.unheard = session.unheard?.filter { ($0 == .you ? yours : theirs).isEmpty }
        let said = lines(
            you: yours, youOffset: session.youOffset ?? 0, them: theirs, turns: turns,
            themOffset: session.themOffset ?? 0, me: session.me, with: session.with)
        if !FileManager.default.fileExists(atPath: notes.path) {
            try FileManager.default.createDirectory(at: notes, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        }
        return try writeNote(note(session, lines: said, timeZone: timeZone), started: session.started, into: notes, timeZone: timeZone)
    }

    /// The loudest sample of a track, 0 to 1; a missing or unreadable track is silent.
    private func peak(of track: URL) -> Float {
        guard let file = try? AVAudioFile(forReading: track),
            let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 16_000)
        else { return 0 }
        var loudest: Float = 0
        while file.framePosition < file.length, (try? file.read(into: buffer)) != nil, buffer.frameLength > 0 {
            for channel in 0..<Int(buffer.format.channelCount) {
                for frame in 0..<Int(buffer.frameLength) { loudest = max(loudest, abs(buffer.floatChannelData?[channel][frame] ?? 0)) }
            }
        }
        return loudest
    }

    private func hasAudio(_ track: URL) throws -> Bool {
        try seconds(track) > 0
    }

    private func seconds(_ track: URL) throws -> TimeInterval {
        guard FileManager.default.fileExists(atPath: track.path) else { return 0 }
        let file = try AVAudioFile(forReading: track)
        return Double(file.length) / file.fileFormat.sampleRate
    }
}
