import AVFoundation
import Testing

@testable import MeetCore

private final class Verdicts: @unchecked Sendable {
    var all: [(at: Int, wrong: Bool)] = []
    var written = 0
}

/// Writes `count` buffers that each claim 10 ms, at the times `at` gives, nil buffers where
/// `usable` says so, and returns when the verdict changed, by buffer number.
private func written(
    count: Int, side: Side = .them, at: (Int) -> Double, usable: (Int) -> Bool = { _ in true }, restartAt: Int? = nil
) throws -> [(at: Int, wrong: Bool)] {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("warning-\(UUID().uuidString).caf")
    defer { try? FileManager.default.removeItem(at: url) }
    let verdicts = Verdicts()
    let track = try TrackWriter(url, side: side, zero: 0) { event in
        if case .garbled(_, let wrong) = event { verdicts.all.append((verdicts.written, wrong)) }
    }
    let format = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)!
    let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 480)!
    buffer.frameLength = 480
    for number in 0..<count {
        verdicts.written = number
        if number == restartAt { track.restarted() }
        let time = AVAudioTime.hostTime(forSeconds: 100 + at(number))
        if usable(number) { track.write(buffer, hostTime: time) } else { track.unusable(hostTime: time) }
    }
    track.close()
    return verdicts.all
}

/// A headset lowers its rate and the format still says the old one: each buffer takes twice as long.
@Test func halfTheToldRateIsWarnedAboutAfterSomeSeconds() throws {
    let verdicts = try written(count: 500, at: { Double($0) * 0.02 })
    #expect(verdicts.map(\.wrong) == [true])
    let seconds = Double(verdicts.first?.at ?? 0) * 0.02
    #expect(seconds >= 5 && seconds < 7, "\(seconds)")
}

@Test func lateBuffersAtTheRightRateAreNotWarnedAbout() throws {
    let late = try written(count: 2000, at: { Double($0) * 0.01 + Double($0 / 20) * 0.15 })
    #expect(late.isEmpty)
    // A device change leaves a long gap.
    let changed = try written(count: 2000, at: { Double($0) * 0.01 + ($0 < 1000 ? 0 : 10) })
    #expect(changed.isEmpty)
}

@Test func buffersThatCannotBeUsedAreWarnedAboutUntilTheyCanBeAgain() throws {
    let verdicts = try written(count: 2000, at: { Double($0) * 0.01 }, usable: { $0 >= 1000 })
    #expect(verdicts.map(\.wrong) == [true, false])
}

@Test func aGarbledOtherSideIsSaidOnceAndLeavesTheRowWhenItIsRightAgain() async throws {
    final class Steps: @unchecked Sendable { var n = 0 }
    let steps = Steps()
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.device(.them, "AirPods"), .garbled(.them, true)]
    let terminal = FakeTerminal(["y", ""], key: nil)
    terminal.onStatus = { line, terminal in
        guard line.contains("them") else { return }
        steps.n += 1
        clock.advance(16)
        if steps.n == 5 {
            // Heard again, and only then right again, so no tick falls between with neither.
            capture.emit(.level(.them, 0.5))
            capture.emit(.garbled(.them, false))
        }
        if steps.n > 5 && line.contains("them [") { terminal.press(.stop) }
    }
    _ = await record(env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), now: clock.now, tick: .milliseconds(5))
    #expect(terminal.said.filter { $0.hasPrefix("The other side is not being recorded properly.") }.count == 1)
    #expect(terminal.everything.contains("them NOT RECORDED"))
    // One line about that side, not the silence warning beside it.
    #expect(!terminal.said.contains { $0.hasPrefix("them: nothing heard yet") })
}

/// 44,100 told as 48,000 is about 9 percent slow and still transcribes, so it says nothing. A third
/// slower does not.
@Test func onlyARateFarFromTheToldOneIsWarnedAbout() throws {
    #expect(try written(count: 2000, at: { Double($0) * 0.01 * 48_000 / 44_100 }).isEmpty)
    #expect(try written(count: 2000, at: { Double($0) * 0.015 }).map(\.wrong) == [true])
}

/// The microphone's buffers each carry their own rate.
@Test func theMicrophoneIsNeverWatched() throws {
    #expect(try written(count: 1000, side: .you, at: { Double($0) * 0.02 }).isEmpty)
}

/// The person may have done what the line says, with nobody speaking yet. A side still wrong after
/// the restart is said again.
@Test func aRestartTakesTheVerdictBackAndWatchesAfresh() throws {
    let verdicts = try written(count: 2000, at: { Double($0) * 0.02 }, restartAt: 1000)
    #expect(verdicts.map(\.wrong) == [true, false, true])
    #expect(verdicts.dropFirst().first?.at == 1000)
}

/// No levels arrive while buffers cannot be read, so the silence clock starts again with the sound.
@Test func aSideThatIsRightAgainIsNotAtOnceCalledSilent() async throws {
    final class Steps: @unchecked Sendable { var cleared = false }
    let steps = Steps()
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.device(.them, "AirPods"), .garbled(.them, true)]
    let terminal = FakeTerminal(["y", ""], key: nil)
    terminal.onStatus = { line, terminal in
        if !steps.cleared && line.contains("them NOT RECORDED") {
            steps.cleared = true
            clock.advance(30)
            capture.emit(.garbled(.them, false))
        } else if steps.cleared && !line.contains("them NOT RECORDED") {
            terminal.press(.stop)
        }
    }
    _ = await record(env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), now: clock.now, tick: .milliseconds(5))
    #expect(!terminal.said.contains { $0.hasPrefix("them: nothing heard yet") })
}
