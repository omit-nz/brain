import AVFoundation
import Foundation
import Testing

@testable import MeetCore

/// A synthetic buffer: `seconds` of a quiet constant at `rate`, in `channels`.
private func buffer(_ seconds: Double, rate: Double = 16_000, channels: AVAudioChannelCount = 1) -> AVAudioPCMBuffer {
    let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: channels)!
    let frames = AVAudioFrameCount(seconds * rate)
    let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames)!
    buffer.frameLength = frames
    for channel in 0..<Int(channels) {
        for i in 0..<Int(frames) { buffer.floatChannelData![channel][i] = 0.1 }
    }
    return buffer
}

private func written(_ write: (TrackWriter, (Double) -> UInt64) -> Void) throws -> Double {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("track-\(UUID().uuidString).caf")
    defer { try? FileManager.default.removeItem(at: url) }
    let track = try TrackWriter(url, side: .you, zero: 100, events: { _ in })
    write(track, { AVAudioTime.hostTime(forSeconds: $0) })
    track.close()
    return Double(try AVAudioFile(forReading: url).length) / TrackWriter.rate
}

@Test func aDeviceChangePadsTheGap() throws {
    // One second heard, nothing for two and a half, then one more: the file holds 4.5 s.
    let length = try written { track, at in
        track.write(buffer(1), hostTime: at(101))
        track.write(buffer(1), hostTime: at(104.5))
    }
    #expect(abs(length - 4.5) < 0.01)
}

@Test func jitterBetweenBuffersAddsNothing() throws {
    let length = try written { track, at in
        track.write(buffer(1), hostTime: at(101))
        track.write(buffer(1), hostTime: at(102.03))
    }
    #expect(abs(length - 2) < 0.01)
}

@Test func aNewDeviceFormatKeepsTheTimeline() throws {
    // AirPods answer at another rate with two channels, a second after the first buffer ends.
    let length = try written { track, at in
        track.write(buffer(1), hostTime: at(101))
        track.write(buffer(1, rate: 48_000, channels: 2), hostTime: at(103))
    }
    // The new buffer starts 2 s in. The resampler keeps its last few hundredths until more arrives.
    #expect(length > 2.9 && length <= 3.001, "\(length)")
}

@Test func aFailedRestartIsTriedAgainUntilItWorks() async throws {
    let queue = DispatchQueue(label: "test")
    let tries = Counter()
    let revival = Revival(queue: queue, delay: .milliseconds(5))
    queue.async { revival.revive { tries.next() == 3 } }
    try await Task.sleep(for: .milliseconds(100))
    #expect(tries.count == 3)
}

@Test func aStoppedRevivalTriesNoMore() async throws {
    let queue = DispatchQueue(label: "test")
    let tries = Counter()
    let revival = Revival(queue: queue, delay: .milliseconds(5))
    queue.async { revival.revive { _ = tries.next(); return false } }
    try await Task.sleep(for: .milliseconds(30))
    queue.sync { revival.stop() }
    let after = tries.count
    try await Task.sleep(for: .milliseconds(30))
    #expect(after >= 2)
    #expect(tries.count == after)
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0
    var count: Int { lock.withLock { value } }
    func next() -> Int { lock.withLock { value += 1; return value } }
}

@Test func aCallThatDiedStillHasItsLength() async throws {
    let folders = try Folders()
    let folder = folders.env.work.appendingPathComponent("s")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let track = try TrackWriter(folder.appendingPathComponent("you.caf"), side: .you, zero: 0, events: { _ in })
    track.write(buffer(1), hostTime: AVAudioTime.hostTime(forSeconds: 10))
    track.write(buffer(1), hostTime: AVAudioTime.hostTime(forSeconds: 10 + 179))
    track.close()
    // The process died, so there is no `ended`.
    try Session(started: Date(), consentAt: Date(), me: "riley", with: [], notes: folders.env.notes.path).save(folder)
    let finisher = Engines(transcriber: Nothing(), diariser: Nothing(), timeZone: .current)
    #expect(await retry(env: folders.env, terminal: FakeTerminal(), finisher: finisher) == 0)
    let name = try #require(try FileManager.default.contentsOfDirectory(atPath: folders.env.notes.path).first)
    let text = try String(contentsOf: folders.env.notes.appendingPathComponent(name), encoding: .utf8)
    #expect(text.contains("\nminutes: 3\n"))
}

private struct Nothing: Transcriber, Diariser {
    func transcribe(_ audio: URL, locale: Locale) async throws -> [Heard] { [] }
    func turns(_ audio: URL) async throws -> [Turn] { [] }
}

@Test func aSilentTrackIsEmptyNotAFailure() async throws {
    let folders = try Folders()
    let folder = folders.env.work.appendingPathComponent("s")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let track = try TrackWriter(folder.appendingPathComponent("them.caf"), side: .them, zero: 0, events: { _ in })
    track.write(buffer(1), hostTime: AVAudioTime.hostTime(forSeconds: 10))
    track.close()
    let note = try await Engines(transcriber: Nothing(), diariser: Nothing()).finish(
        folder, Session(started: Date(), consentAt: Date(), me: "riley", with: [], notes: folders.env.notes.path))
    #expect(try String(contentsOf: note, encoding: .utf8).contains("Nothing was heard."))
}

@Test func dropAsksAndRefusesAPipe() async throws {
    let folders = try Folders()
    try folders.left("a", started: Date())
    #expect(await drop(env: folders.env, terminal: FakeTerminal(["y"], interactive: false)) == 1)
    #expect(await drop(env: folders.env, terminal: FakeTerminal([""])) == 0)
    #expect(folders.sessions == ["a"])
    let terminal = FakeTerminal(["y"])
    #expect(await drop(env: folders.env, terminal: terminal) == 0)
    #expect(terminal.said.contains("Delete 1 recording, 1 never written up? [y/N] "))
    #expect(folders.sessions.isEmpty)
}

@Test func checkFetchesNothingForAPipe() async {
    let fetched = Counter()
    let code = await check(terminal: FakeTerminal(interactive: false), capture: FakeCapture(), prepare: { _ = fetched.next() }, playSound: {}, pause: { _ in })
    #expect(code == 1)
    #expect(fetched.count == 0)
}

@Test func theStatusLineFitsEightyColumns() {
    let line = statusLine(
        elapsed: 3 * 3600, peaks: [:], silent: [.you, .them],
        devices: [.you: "MacBook Pro Microphone of Somebody", .them: "MacBook Pro Speakers and more words"])
    #expect(line.count <= 79, "\(line.count): \(line)")
    #expect(line.contains("you silent: MacBook Pro Micro"))
    #expect(line.contains("them silent: MacBook Pro Speak"))
}

@Test func aSessionThatCannotBeReadStillExpires() throws {
    let folders = try Folders()
    let folder = folders.env.work.appendingPathComponent("broken")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    try Data("{".utf8).write(to: folder.appendingPathComponent("session.json"))
    expire(folders.env, now: Date() + 6 * 86400, terminal: FakeTerminal())
    #expect(folders.sessions == ["broken"])
    expire(folders.env, now: Date() + 8 * 86400, terminal: FakeTerminal())
    #expect(folders.sessions.isEmpty)
}

/// Voice processing hands the microphone over as nine channels with the voice on the first.
@Test func aVoiceProcessedMicrophoneIsHeardOnItsFirstChannel() {
    let layout = AVAudioChannelLayout(layoutTag: kAudioChannelLayoutTag_Unknown | 9)!
    let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, interleaved: false, channelLayout: layout)
    let multi = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 48_000)!
    multi.frameLength = 48_000
    for channel in 1..<9 { memset(multi.floatChannelData![channel], 0, Int(multi.frameLength) * MemoryLayout<Float>.size) }
    for i in 0..<Int(multi.frameLength) { multi.floatChannelData![0][i] = 0.5 }
    let peaks = Peaks()
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("track-\(UUID().uuidString).caf")
    defer { try? FileManager.default.removeItem(at: url) }
    let track = try? TrackWriter(url, side: .you, zero: 0, events: { peaks.note($0) })
    track?.write(multi, hostTime: AVAudioTime.hostTime(forSeconds: 1))
    track?.close()
    #expect(peaks.top > 0.4)
}

private final class Peaks: @unchecked Sendable {
    private let lock = NSLock()
    private var peak: Float = 0
    func note(_ event: CaptureEvent) {
        if case .level(_, let value) = event { lock.withLock { peak = max(peak, value) } }
    }
    var top: Float { lock.withLock { peak } }
}
