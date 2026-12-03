import AVFoundation
import Foundation

/// Sessions left to write up, oldest first, each watched one first cut back to what it vouched for.
/// `cutAway` is told of each that had nothing left.
public func recoverable(in work: URL, cutAway: (Session) -> Void = { _ in }) -> [URL] {
    unfinished(in: work).filter { folder in
        guard let lock = FileLock(folder) else { return false }
        defer { withExtendedLifetime(lock) {} }
        let session = try? Session.read(folder)
        if settle(folder) { return true }
        if let session { cutAway(session) }
        return false
    }
}

/// Takes from a session a watch left what a read made since says against it. False when that could
/// not be saved, and then nothing of the call is kept.
@discardableResult
func withdraw(_ read: Reading, from session: inout Session, in folder: URL, held: URL) -> Bool {
    guard var watched = session.watched else { return true }
    watched.withdraw(read)
    session.vouch(watched, held: held)
    if (try? session.save(folder)) != nil { return true }
    try? FileManager.default.removeItem(at: folder)
    return false
}

/// Cuts a watched session back to what it vouched for, before anything can fail to write it up.
/// False when none of its audio may be written up. A call started by hand is left as it is.
public func settle(_ folder: URL) -> Bool {
    guard var session = try? Session.read(folder) else {
        // A watched call that cannot be read cannot be cut, so none of it stays. One started by hand is
        // writeUp's to report.
        guard Session.isWatched(folder) else { return true }
        try? FileManager.default.removeItem(at: folder)
        return false
    }
    guard let watched = session.watched else { return true }
    guard cut(folder, session, to: watched.keepUntil) else {
        try? FileManager.default.removeItem(at: folder)
        return false
    }
    session.ended = watched.keepUntil
    try? session.save(folder)
    return true
}

/// True when what is left of both tracks lies before `keep`, and something is left.
private func cut(_ folder: URL, _ session: Session, to keep: Date) -> Bool {
    let files = FileManager.default
    var left = false
    for (name, offset) in [("you.caf", session.youOffset), ("them.caf", session.themOffset)] {
        let track = folder.appendingPathComponent(name)
        guard files.fileExists(atPath: track.path) else { continue }
        do {
            // Without its offset there is no telling which part of a track was vouched for.
            guard let offset else { throw CocoaError(.fileReadUnknown) }
            try trim(track, keepSeconds: keep.timeIntervalSince(session.started) - offset)
        } catch {
            // A track that can be neither cut nor removed may hold too much: nothing is written up.
            do { try files.removeItem(at: track) } catch { return false }
        }
        left = left || files.fileExists(atPath: track.path)
    }
    return left
}

/// Cuts a track back to its first `keepSeconds`: what is kept is written to a new file that takes
/// the old one's place. Nothing to keep removes the track.
public func trim(_ track: URL, keepSeconds: TimeInterval) throws {
    guard keepSeconds > 0 else { return try FileManager.default.removeItem(at: track) }
    let file = try AVAudioFile(forReading: track)
    var left = AVAudioFramePosition(keepSeconds * file.fileFormat.sampleRate)
    guard left < file.length else { return }
    let cut = track.deletingPathExtension().appendingPathExtension("cut.caf")
    defer { try? FileManager.default.removeItem(at: cut) }
    let out = try AVAudioFile(forWriting: cut, settings: file.fileFormat.settings)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: cut.path)
    guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 65_536) else {
        throw CocoaError(.fileWriteUnknown)
    }
    while left > 0 {
        try file.read(into: buffer, frameCount: AVAudioFrameCount(min(left, 65_536)))
        guard buffer.frameLength > 0 else { throw CocoaError(.fileReadCorruptFile) }
        try out.write(from: buffer)
        left -= AVAudioFramePosition(buffer.frameLength)
    }
    out.close()
    guard rename(cut.path, track.path) == 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
}
