import AVFoundation
import Foundation
import Testing

@testable import MeetCore

private func seconds(_ url: URL) throws -> Double {
    let file = try AVAudioFile(forReading: url)
    return Double(file.length) / file.fileFormat.sampleRate
}

private func track(_ length: Double) throws -> URL {
    let folder = try Folders().env.work
    let url = folder.appendingPathComponent("you.caf")
    try writeAudio(url, seconds: length)
    return url
}

@Test func `trim cuts a real track at the keep time`() throws {
    let url = try track(10)
    try trim(url, keepSeconds: 4.5)
    #expect(try seconds(url) == 4.5)
    let mode = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
    #expect(try FileManager.default.contentsOfDirectory(atPath: url.deletingLastPathComponent().path) == ["you.caf"])
    // What is kept is the start of the track, sample for sample.
    let file = try AVAudioFile(forReading: url)
    let buffer = try #require(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)))
    try file.read(into: buffer)
    let samples = UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength))
    #expect(abs(Double(samples[0]) - 0) < 0.001)
    #expect(abs(Double(samples[samples.count - 1]) - Double(samples.count - 1) / 200_000) < 0.001)
}

@Test func `a keep time past the end leaves the track as it is`() throws {
    let url = try track(2)
    try trim(url, keepSeconds: 60)
    #expect(try seconds(url) == 2)
}

@Test func `a keep time at or before the start removes the track`() throws {
    for keep in [0.0, -6] {
        let url = try track(2)
        try trim(url, keepSeconds: keep)
        #expect(!FileManager.default.fileExists(atPath: url.path))
    }
}

@Test func `a track that cannot be read is not trimmed`() throws {
    let url = try Folders().env.work.appendingPathComponent("you.caf")
    try Data("synthetic".utf8).write(to: url)
    #expect(throws: (any Error).self) { try trim(url, keepSeconds: 4) }
}

private let t0 = Date(timeIntervalSince1970: 1_796_000_000)

/// A session a killed watch left: both tracks real, started at `t0`.
private func left(
    _ folders: Folders, _ name: String = "s", watched: Watched?, offsets: (Double?, Double?) = (0.5, 1), notes: URL? = nil
) throws -> URL {
    let folder = try folders.left(name, started: t0, notes: notes)
    var session = try Session.read(folder)
    session.watched = watched
    (session.youOffset, session.themOffset) = offsets
    try session.save(folder)
    for track in ["you.caf", "them.caf"] { try writeAudio(folder.appendingPathComponent(track), seconds: 12) }
    return folder
}

/// Vouched for until `keep` seconds in.
private func vouched(_ keep: Double, silent: Bool = false, hold: Bool = false) -> Watched {
    var watched = Watched(room: "r1", cleanUntil: t0 + keep + 6)
    watched.silent = silent
    watched.hold = hold
    return watched
}

private func length(_ folder: URL, _ track: String) throws -> Double {
    try seconds(folder.appendingPathComponent(track))
}

private func has(_ folder: URL, _ track: String) -> Bool {
    FileManager.default.fileExists(atPath: folder.appendingPathComponent(track).path)
}

@Test func `settling cuts each track where it lies on the clock`() throws {
    let folders = try Folders()
    let folder = try left(folders, watched: vouched(4))
    #expect(settle(folder))
    #expect(try length(folder, "you.caf") == 3.5)
    #expect(try length(folder, "them.caf") == 3)
    #expect(try Session.read(folder).ended == t0 + 4)
    // Settling again changes nothing.
    #expect(settle(folder))
    #expect(try length(folder, "you.caf") == 3.5)
}

@Test func `a watch session that cannot be read is removed and a hand run's is left`() throws {
    let folders = try Folders()
    let watched = try left(folders, watched: vouched(4))
    let byHand = try left(folders, "t", watched: nil)
    for file in [watched.appendingPathComponent("watch.json"), byHand.appendingPathComponent("session.json")] {
        try Data("synthetic".utf8).write(to: file)
    }
    #expect(recoverable(in: folders.env.work).map(\.lastPathComponent) == ["t"])
    #expect(folders.sessions == ["t"])
}

@Test func `a watched call that vouched for nothing is deleted`() throws {
    for watched in [vouched(0), vouched(-6), vouched(40, silent: true)] {
        let folders = try Folders()
        let folder = try left(folders, watched: watched)
        #expect(!settle(folder))
        #expect(folders.sessions.isEmpty)
    }
}

/// Killed between the start of a watched call and its first poll after: the start vouched for nothing.
@Test func `a call killed before its first poll is deleted, never finished as a hand run`() async throws {
    let folders = try Folders()
    var tracker = Tracker()
    let read = Reading(asOf: t0, presenceAt: t0, marginMs: 6000, room: "r1", hold: false, clean: true, why: nil, guests: [])
    _ = tracker.step(read: .success(read), sent: t0, now: t0, hearing: true, people: .allow)
    var session = Session(started: t0, consentAt: t0, me: "robin", with: [], notes: folders.env.notes.path)
    session.vouch(try #require(tracker.watched), held: folders.root)
    let folder = folders.env.work.appendingPathComponent("s")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    try session.save(folder)
    try writeAudio(folder.appendingPathComponent("you.caf"), seconds: 3)
    let finisher = FakeFinisher()
    #expect(await retry(env: folders.env, terminal: FakeTerminal(), finisher: finisher) == 0)
    #expect(finisher.finished.isEmpty)
    #expect(folders.sessions.isEmpty)
}

@Test func `a track with no known place on the clock, or that cannot be cut, is deleted`() throws {
    let folders = try Folders()
    let folder = try left(folders, watched: vouched(4), offsets: (nil, 1))
    #expect(settle(folder))
    #expect(!has(folder, "you.caf") && has(folder, "them.caf"))
    let broken = try left(folders, "t", watched: vouched(4))
    try Data("synthetic".utf8).write(to: broken.appendingPathComponent("them.caf"))
    #expect(settle(broken))
    #expect(has(broken, "you.caf") && !has(broken, "them.caf"))
}

@Test func `a call whose tracks all begin after the keep time is deleted`() throws {
    let folders = try Folders()
    let folder = try left(folders, watched: vouched(4), offsets: (5, 9))
    #expect(!settle(folder))
    #expect(folders.sessions.isEmpty)
}

/// Audio that could be neither cut nor removed is never written up.
@Test func `a track that cannot be cut or removed stops the write up`() throws {
    let folders = try Folders()
    let folder = try left(folders, watched: vouched(4))
    try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: folder.path)
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path) }
    #expect(!settle(folder))
}

@Test func `a watch session with no keepUntil is deleted by retry, by the hand run's recovery and by watch start`() async throws {
    let retried = try Folders()
    _ = try left(retried, watched: vouched(-6))
    let finisher = FakeFinisher()
    #expect(await retry(env: retried.env, terminal: FakeTerminal(), finisher: finisher) == 0)
    #expect(retried.sessions.isEmpty && finisher.finished.isEmpty)

    let byHand = try Folders()
    _ = try left(byHand, watched: vouched(-6))
    let terminal = FakeTerminal(["n"])
    _ = await record(env: byHand.env, terminal: terminal, capture: FakeCapture(), finisher: finisher, source: nil, people: nil, now: { t0 + 60 }, steady: { 0 })
    #expect(!terminal.everything.contains("Transcribe it now?"))
    #expect(byHand.sessions.isEmpty)

    let watch = try Folders()
    _ = try left(watch, watched: vouched(-6))
    #expect(recoverable(in: watch.env.work).isEmpty)
    #expect(watch.sessions.isEmpty)
}

@Test func `the hand run's recovery cuts a watched call before it asks`() async throws {
    let folders = try Folders()
    let folder = try left(folders, watched: vouched(4))
    _ = await record(env: folders.env, terminal: FakeTerminal(["n", "n"]), capture: FakeCapture(), finisher: FakeFinisher(), source: nil, people: nil, now: { t0 + 60 }, steady: { 0 })
    #expect(try length(folder, "you.caf") == 3.5)
}

@Test func `a transcription failure never leaves an untrimmed track`() async throws {
    let folders = try Folders()
    let folder = try left(folders, watched: vouched(4))
    let finisher = FakeFinisher()
    finisher.fails = true
    #expect(await retry(env: folders.env, terminal: FakeTerminal(), finisher: finisher) == 1)
    #expect(try length(folder, "you.caf") == 3.5)
}

@Test func `a hand run left by Ctrl-C is never deleted by watch recovery`() throws {
    let folders = try Folders()
    let folder = try left(folders, watched: nil)
    #expect(recoverable(in: folders.env.work).map(\.lastPathComponent) == ["s"])
    #expect(try length(folder, "you.caf") == 12)
}

private struct SilentTranscriber: Transcriber {
    func transcribe(_ audio: URL, locale: Locale) async throws -> [Heard] { [] }
}

private struct SilentDiariser: Diariser {
    func turns(_ audio: URL) async throws -> [Turn] { [] }
}

/// Recovery reads where the note goes from the session, not from what brain would choose now.
@Test func a_recovered_held_session_stays_held() async throws {
    let folders = try Folders()
    let held = folders.root.appendingPathComponent("held")
    var session = Session(started: t0, consentAt: t0, me: "robin", with: [], notes: folders.env.notes.path)
    session.vouch(vouched(4, hold: true), held: held)
    _ = try left(folders, watched: session.watched, notes: URL(fileURLWithPath: session.notes))
    let finisher = Engines(transcriber: SilentTranscriber(), diariser: SilentDiariser())
    #expect(await retry(env: folders.env, terminal: FakeTerminal(), finisher: finisher) == 0)
    #expect(try FileManager.default.contentsOfDirectory(atPath: held.path).count == 1)
    #expect(try FileManager.default.contentsOfDirectory(atPath: folders.env.notes.path).isEmpty)
}

/// Audio times stand still while the Mac sleeps, so the track is told how long it has slept.
@Test func `a sleep is written to a track as silence`() throws {
    let url = try Folders().env.work.appendingPathComponent("you.caf")
    final class Mac: @unchecked Sendable {
        var slept = 7.0
        var offsets: [Double] = []
    }
    let mac = Mac()
    let track = try TrackWriter(url, side: .you, zero: 100, slept: { mac.slept }) { event in
        if case .started(_, let offset) = event { mac.offsets.append(offset) }
    }
    let format = try #require(AVAudioFormat(standardFormatWithSampleRate: TrackWriter.rate, channels: 1))
    let second = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(TrackWriter.rate)))
    second.frameLength = second.frameCapacity
    mac.slept += 3
    track.write(second, hostTime: AVAudioTime.hostTime(forSeconds: 100))
    mac.slept += 90
    track.write(second, hostTime: AVAudioTime.hostTime(forSeconds: 101))
    track.close()
    #expect(mac.offsets.map { ($0 * 1000).rounded() } == [3000])
    // One second heard, ninety asleep, one more heard.
    #expect(abs(try seconds(url) - 92) < 0.01)
}

@Test func `a sleep stops being written at the first write that fails`() throws {
    let folder = try Folders().env.work
    let url = folder.appendingPathComponent("you.caf")
    final class Mac: @unchecked Sendable { var slept = 0.0 }
    let mac = Mac()
    let track = try TrackWriter(url, side: .you, zero: 100, slept: { mac.slept }, events: { _ in })
    let format = try #require(AVAudioFormat(standardFormatWithSampleRate: TrackWriter.rate, channels: 1))
    let second = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(TrackWriter.rate)))
    second.frameLength = second.frameCapacity
    track.write(second, hostTime: AVAudioTime.hostTime(forSeconds: 100))
    // From here the track takes no writes: its descriptor only reads.
    let reading = open("/dev/null", O_RDONLY)
    defer { close(reading) }
    let held = try descriptor(of: url)
    try #require(dup2(reading, held) == held)
    let heard = folder.appendingPathComponent("stderr")
    let log = open(heard.path, O_CREAT | O_WRONLY, 0o600)
    let before = dup(2)
    mac.slept = 100
    dup2(log, 2)
    track.write(second, hostTime: AVAudioTime.hostTime(forSeconds: 101))
    dup2(before, 2)
    close(before)
    close(log)
    let lines = try String(contentsOf: heard, encoding: .utf8).components(separatedBy: "could not write the you side").count - 1
    // One for the silence, one for the buffer after it.
    #expect(lines == 2)
}
