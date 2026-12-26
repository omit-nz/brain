import Foundation
import Testing

@testable import MeetCore

private let name = "Zebedee Quill"
private let line = "Say this to them: \"Mind if I record this? It's for my notes, and my AI assistant helps me write them up.\""
private let consent = "Has everyone on the call agreed to being recorded? [y/N] "
private let who = "Who else is on the call? (names, comma separated, or Enter) "

private func run(_ folders: Folders, _ terminal: FakeTerminal, _ capture: FakeCapture, _ finisher: FakeFinisher, people: People = Asked(.allow), clock: Clock = Clock()) async -> Int32 {
    await record(env: folders.env, terminal: terminal, capture: capture, finisher: finisher, people: people, now: clock.now, tick: .milliseconds(5))
}

@Test(arguments: [["", ""], ["n", ""], ["maybe", ""], ["yes", ""], []])
func noAnswerRecordsNothing(_ answers: [String]) async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let terminal = FakeTerminal(answers)
    #expect(await run(folders, terminal, capture, FakeFinisher()) == 0)
    #expect(capture.starts == 0)
    #expect(folders.sessions.isEmpty)
    #expect(terminal.said.contains("Nothing was recorded."))
}

@Test func nonTerminalRunsNothing() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    #expect(await run(folders, FakeTerminal(["y", ""], interactive: false), capture, FakeFinisher()) == 1)
    #expect(capture.starts == 0)
}

@Test func consentIsOnDiskBeforeCapture() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    _ = await run(folders, FakeTerminal(["Y", "\(name), Ana ,"]), capture, FakeFinisher())
    let session = try #require(capture.atStart)
    #expect(session.with == [name, "Ana"])
    #expect(session.me == "riley")
    #expect(session.notes == folders.env.notes.path)
}

@Test func discardLeavesNoAudioAndNoNames() async throws {
    let folders = try Folders()
    let finisher = FakeFinisher()
    #expect(await run(folders, FakeTerminal(["y", name], key: .discard), FakeCapture(), finisher) == 0)
    #expect(folders.sessions.isEmpty)
    #expect(finisher.finished.isEmpty)
}

@Test func hangupKeepsTheAudio() async throws {
    let folders = try Folders()
    let finisher = FakeFinisher()
    let capture = FakeCapture()
    #expect(await run(folders, FakeTerminal(["y", ""], key: .keep), capture, finisher) == 0)
    #expect(capture.stops == 1)
    #expect(finisher.finished.isEmpty)
    let folder = folders.env.work.appendingPathComponent(try #require(folders.sessions.first))
    for file in ["you.caf", "them.caf", "session.json"] {
        #expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent(file).path))
    }
}

@Test func aFailedTranscriptionKeepsTheAudioAndRetryFindsItsOffsets() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    capture.events = [.started(.you, offset: 0.5), .started(.them, offset: 1.25)]
    let finisher = FakeFinisher()
    finisher.fails = true
    let terminal = FakeTerminal(["y", ""])
    #expect(await run(folders, terminal, capture, finisher) == 1)
    #expect(folders.sessions.count == 1)
    finisher.fails = false
    #expect(await retry(env: folders.env, terminal: terminal, finisher: finisher) == 0)
    let session = try #require(finisher.finished.last)
    #expect(session.youOffset == 0.5)
    #expect(session.themOffset == 1.25)
    #expect(folders.sessions.isEmpty)
}

@Test func aWrittenNoteRemovesTheSession() async throws {
    let folders = try Folders()
    let terminal = FakeTerminal(["y", name])
    #expect(await run(folders, terminal, FakeCapture(), FakeFinisher()) == 0)
    #expect(folders.sessions.isEmpty)
    #expect(terminal.said.contains("Saved. Open it with: brain meetings open"))
}

@Test func anUnfinishedSessionIsOfferedByTimeOnly() async throws {
    let folders = try Folders()
    let clock = Clock()
    try folders.left("old", started: clock.now() - 3600, with: [name])
    let terminal = FakeTerminal(["n", "n"])
    _ = await run(folders, terminal, FakeCapture(), FakeFinisher(), clock: clock)
    let offer = try #require(terminal.said.first { $0.hasPrefix("A recording from ") })
    #expect(offer.hasSuffix(" was never written up. Transcribe it now? [y/N] "))
    #expect(!offer.contains(name))
    #expect(folders.sessions == ["old"])
}

@Test func unfinishedAudioOlderThanSevenDaysGoes() async throws {
    let folders = try Folders()
    let clock = Clock()
    try folders.left("old", started: clock.now() - 8 * 86400)
    try folders.left("recent", started: clock.now() - 6 * 86400)
    expire(in: folders.env.work, now: clock.now())
    #expect(folders.sessions == ["recent"])
}

@Test func silentSidesAreNamedAfterFifteenSeconds() {
    var watch = SilenceWatch(start: 0)
    watch.note(.you, peak: 0.5, at: 10)
    watch.note(.them, peak: 0, at: 14)
    #expect(watch.tick(at: 14.9) == [])
    // `them` sent only silence; a side that sends no level at all is the same.
    #expect(watch.tick(at: 15) == [.them])
    #expect(watch.tick(at: 25) == [.you, .them])
}

@Test func fifteenSilentSecondsWarnsAndNamesTheDevice() async throws {
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.device(.you, "Yeti"), .device(.them, "ASUS speakers")]
    let terminal = FakeTerminal(["y", ""], key: nil)
    terminal.onStatus = { status, terminal in
        if status.contains("silent") { terminal.press(.stop) } else { clock.advance(16) }
    }
    _ = await run(folders, terminal, capture, FakeFinisher(), clock: clock)
    #expect(terminal.everything.contains("them silent: ASUS speakers"))
    #expect(terminal.everything.contains("you silent: Yeti"))
}

/// A terminal without Microphone permission records digital silence; the in-place status row is
/// easy to miss, so the warning goes into the log, and again every minute until the side is heard.
@Test func aSilentSideIsWarnedInTheLogAndAgainEveryMinute() async throws {
    final class Steps: @unchecked Sendable { var n = 0 }
    let steps = Steps()
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.device(.you, "MacBook Pro Microphone"), .device(.them, "ASUS speakers")]
    let terminal = FakeTerminal(["y", ""], key: nil)
    terminal.onStatus = { _, terminal in
        steps.n += 1
        switch steps.n {
        case 1: clock.advance(16)
        case 2: clock.advance(30)
        case 3: clock.advance(31)
        default: terminal.press(.stop)
        }
    }
    _ = await run(folders, terminal, capture, FakeFinisher(), clock: clock)
    let warnings = terminal.said.filter { $0.hasPrefix("you: nothing heard") }
    #expect(warnings.count == 2)
    #expect(warnings.first?.contains("nothing heard yet") == true)
    #expect(warnings.first?.contains("MacBook Pro Microphone") == true)
    #expect(warnings.first?.contains("Privacy & Security, Microphone") == true)
    #expect(terminal.said.filter { $0.hasPrefix("them: nothing heard") }.count == 2)
}

@Test func aSideThatIsHeardIsNeverWarnedAbout() async throws {
    final class Steps: @unchecked Sendable { var n = 0 }
    let steps = Steps()
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", ""], key: nil)
    // Each step waits until the row shows both levels, so the clock never moves ahead of them.
    terminal.onStatus = { line, terminal in
        let heard = line.contains("you [#") && line.contains("them [#")
        let speak = {
            steps.n += 1
            clock.advance(10)
            capture.emit(.level(.you, 0.5))
            capture.emit(.level(.them, 0.5))
        }
        switch steps.n {
        case 0: speak()
        case 1 where heard: speak()
        case 2 where heard:
            terminal.press(.stop)
        default: break
        }
    }
    _ = await run(folders, terminal, capture, FakeFinisher(), clock: clock)
    #expect(steps.n == 2)
    #expect(!terminal.everything.contains("nothing heard"))
}

/// A side once heard has its permission, so a pause after that (the other side listening while you
/// present) shows on the status row only.
@Test func aSideHeardOnceIsNotWarnedInTheLogWhenItPauses() async throws {
    final class Steps: @unchecked Sendable { var n = 0 }
    let steps = Steps()
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", ""], key: nil)
    // Each step waits on what the status row shows, so a tick that slips in early changes nothing.
    terminal.onStatus = { line, terminal in
        let silent = line.contains("you silent")
        switch steps.n {
        case 0:
            steps.n = 1
            clock.advance(16)
        case 1 where silent:
            steps.n = 2
            clock.advance(1)
            capture.emit(.level(.you, 0.5))
            capture.emit(.level(.them, 0.5))
        case 2 where !silent:
            steps.n = 3
            // Past the minute a reminder waits, so only being heard keeps the log quiet.
            clock.advance(61)
        case 3 where silent:
            terminal.press(.stop)
        default: break
        }
    }
    _ = await run(folders, terminal, capture, FakeFinisher(), clock: clock)
    #expect(terminal.said.filter { $0.hasPrefix("you: nothing heard") }.count == 1)
    #expect(terminal.said.filter { $0.hasPrefix("them: nothing heard") }.count == 1)
}

/// `you` starts on Yeti with `events`, is left 20 seconds, then moves to AirPods and stays silent.
/// Returns the warnings about `you` said one second after the move, and all of them at the end.
private func switchToAirPods(after events: [CaptureEvent]) async throws -> (early: Int, all: [String]) {
    final class Steps: @unchecked Sendable { var n = 0, early = -1 }
    let steps = Steps()
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.device(.you, "Yeti")] + events
    let terminal = FakeTerminal(["y", ""], key: nil)
    let warnings: @Sendable () -> [String] = { terminal.said.filter { $0.hasPrefix("you: nothing heard") } }
    // Each step waits on what the log or the row shows, so the clock never moves ahead of an event.
    terminal.onStatus = { line, terminal in
        switch steps.n {
        case 0:
            steps.n = 1
            clock.advance(20)
        case 1:
            steps.n = 2
            capture.emit(.device(.you, "AirPods"))
        case 2 where terminal.said.contains("you: now listening to AirPods"):
            steps.n = 3
            clock.advance(1)
        case 3:
            steps.n = 4
            steps.early = warnings().count
            clock.advance(15)
        case 4 where line.contains("you silent"):
            terminal.press(.stop)
        default: break
        }
    }
    _ = await run(folders, terminal, capture, FakeFinisher(), clock: clock)
    return (steps.early, warnings())
}

/// A new device can be off or muted, so it is warned about until it is heard, as a device and not
/// a permission. It gets the same 15 seconds any side does, however long the old one had been quiet.
@Test func aNewDeviceThatStaysSilentIsWarnedAboutAfterFifteenSeconds() async throws {
    let (early, all) = try await switchToAirPods(after: [.level(.you, 0.5)])
    #expect(early == 0)
    #expect(all.count == 1)
    #expect(all.first?.contains("AirPods") == true)
    #expect(all.first?.contains("not muted") == true)
    #expect(all.first?.contains("permission") == false)
}

/// A side already warned about is warned again on its new device, not a minute after the old warning.
@Test func aSideWarnedAboutIsWarnedAgainOnItsNewDevice() async throws {
    let (_, all) = try await switchToAirPods(after: [])
    #expect(all.count == 2)
    #expect(all.first?.contains("Yeti") == true)
    #expect(all.last?.contains("AirPods") == true)
    #expect(all.last?.contains("Privacy & Security, Microphone") == true)
}

@Test func aNewDeviceIsNamedAndRecordingCarriesOn() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    capture.events = [.device(.you, "Yeti"), .device(.you, "AirPods")]
    let terminal = FakeTerminal(["y", ""])
    let finisher = FakeFinisher()
    _ = await run(folders, terminal, capture, finisher)
    #expect(terminal.said.contains("you: now listening to AirPods"))
    #expect(finisher.finished.count == 1)
}

@Test func aFailedStartLeavesNoSession() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    capture.fails = true
    let terminal = FakeTerminal(["y", name])
    let finisher = FakeFinisher()
    #expect(await run(folders, terminal, capture, finisher) == 1)
    #expect(terminal.everything.contains("no microphone here"))
    #expect(folders.sessions.isEmpty)
    #expect(finisher.finished.isEmpty)
}

@Test func offsetsAreOnDiskBeforeStop() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    capture.events = [.started(.you, offset: 0.25)]
    _ = await run(folders, FakeTerminal(["y", ""]), capture, FakeFinisher())
    #expect(capture.atStop?.youOffset == 0.25)
}

@Test func theSideNeverHeardIsOnTheSession() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.5), .level(.them, 0)]
    let finisher = FakeFinisher()
    _ = await run(folders, FakeTerminal(["y", ""]), capture, finisher)
    #expect(finisher.finished.map(\.unheard) == [[.them]])
}

@Test func theWordsAskedAreExactly() async throws {
    let folders = try Folders()
    let terminal = FakeTerminal(["y", ""])
    _ = await run(folders, terminal, FakeCapture(), FakeFinisher())
    for words in [line, consent, who, "Recording. Enter stops and transcribes. d then Enter stops and deletes."] {
        #expect(terminal.said.contains(words), "\(words)")
    }
}

@Test func aHeldSessionIsNotOfferedDroppedOrExpired() async throws {
    let folders = try Folders()
    let clock = Clock()
    let folder = try folders.left("live", started: clock.now() - 9 * 86400)
    let held = try #require(FileLock(folder))
    #expect(unfinished(in: folders.env.work).isEmpty)
    expire(in: folders.env.work, now: clock.now())
    #expect(await drop(env: folders.env, terminal: FakeTerminal()) == 0)
    #expect(folders.sessions == ["live"])
    _ = held
}

@Test func dropDeletesWhatWasNeverWrittenUp() async throws {
    let folders = try Folders()
    try folders.left("a", started: Clock().now())
    #expect(await drop(env: folders.env, terminal: FakeTerminal(["y"])) == 0)
    #expect(folders.sessions.isEmpty)
}

@Test func anOfferedHeldCallStaysHeld() async throws {
    let folders = try Folders()
    let chosen = folders.root.appendingPathComponent("held")
    try FileManager.default.createDirectory(at: chosen, withIntermediateDirectories: true)
    try folders.left("old", started: Clock().now(), notes: chosen)
    let finisher = FakeFinisher()
    _ = await run(folders, FakeTerminal(["y", "n"]), FakeCapture(), finisher)
    #expect(finisher.finished.map(\.notes) == [chosen.path])
}

@Test func nothingPrintedHoldsANameOrText() async throws {
    let folders = try Folders()
    let finisher = FakeFinisher()
    finisher.fails = true
    let terminal = FakeTerminal(["y", name])
    _ = await run(folders, terminal, FakeCapture(), finisher)
    _ = await retry(env: folders.env, terminal: terminal, finisher: finisher)
    _ = await drop(env: folders.env, terminal: terminal)
    #expect(!terminal.everything.contains("Zebedee"))
}

@Test func checkSaysWhetherEachSideWasHeard() async throws {
    let capture = FakeCapture()
    capture.events = [.device(.you, "Yeti"), .device(.them, "ASUS"), .level(.you, 0.4), .level(.them, 0)]
    let terminal = FakeTerminal(key: nil)
    let code = await check(terminal: terminal, capture: capture, playSound: {}, pause: { _ in })
    #expect(code == 1)
    #expect(terminal.said.contains("you: heard (Yeti)"))
    #expect(terminal.said.contains("them: SILENT (ASUS)"))
}

@Test func checkRefusesANonTerminalAndKeepsNoAudio() async throws {
    let refused = FakeCapture()
    #expect(await check(terminal: FakeTerminal(interactive: false), capture: refused, playSound: {}, pause: { _ in }) == 1)
    #expect(refused.starts == 0)
    for key in [Key?.none, .keep] {
        let capture = FakeCapture()
        let code = await check(terminal: FakeTerminal(key: key), capture: capture, playSound: {}, pause: { _ in
            if key != nil { try? await Task.sleep(for: .seconds(5)) }
        })
        #expect(code == (key == nil ? 1 : 130))
        #expect(capture.stops == 1)
        let folder = try #require(capture.folder)
        #expect(!FileManager.default.fileExists(atPath: folder.path))
    }
}

@Test func aNewRunExpiresOldAudioBeforeOfferingAny() async throws {
    let folders = try Folders()
    let clock = Clock()
    try folders.left("old", started: clock.now() - 8 * 86400)
    let terminal = FakeTerminal(["n"])
    _ = await run(folders, terminal, FakeCapture(), FakeFinisher(), clock: clock)
    #expect(folders.sessions.isEmpty)
    #expect(!terminal.said.contains { $0.hasPrefix("A recording from ") })
}

@Test func enterDoesNotCutACheckShort() async throws {
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.4), .level(.them, 0.4)]
    let code = await check(terminal: FakeTerminal(key: .stop), capture: capture, playSound: {}, pause: { _ in
        try? await Task.sleep(for: .milliseconds(20))
    })
    #expect(code == 0)
}

/// Gives one answer, and keeps the names it was asked about.
private final class Asked: People, @unchecked Sendable {
    private let lock = NSLock()
    private let verdict: Verdict
    private(set) var asked: [[String]] = []
    private(set) var noted: [[String]] = []
    private let keeps: Bool

    init(_ verdict: Verdict, keeps: Bool = true) {
        self.verdict = verdict
        self.keeps = keeps
    }

    func noteDecline(_ names: [String]) async -> Bool {
        lock.withLock { noted.append(names) }
        return keeps
    }

    func mayRecord(_ names: [String]) async -> Verdict {
        lock.withLock { asked.append(names) }
        return verdict
    }
}

@Test func aCallThatCannotBeCheckedIsNotRecorded() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", name, "y"])
    #expect(await run(folders, terminal, capture, FakeFinisher(), people: Asked(.failed)) == 1)
    #expect(capture.starts == 0)
    #expect(folders.sessions.isEmpty)
    #expect(terminal.said.contains("Not recording: brain could not check whether someone on this call asked not to be recorded. Updating brain may help."))
}

private let asksAgain = "brain does not clear \(name) for recording without a yes: they said no before, or brain lost its record. Have they agreed to being recorded on this call? [y/N] "

@Test(arguments: [[], [""], ["n"], ["yes"]])
func anEarlierNoStandsWithoutAYesForThisCall(_ answer: [String]) async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", "\(name), Ana"] + answer)
    #expect(await run(folders, terminal, capture, FakeFinisher(), people: Asked(.deny([name]))) == 0)
    #expect(terminal.said.contains(asksAgain))
    #expect(capture.starts == 0)
    #expect(folders.sessions.isEmpty)
}

@Test func aYesForThisCallRecordsItAndChangesNothingBrainKnows() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let people = Asked(.deny([name]))
    let terminal = FakeTerminal(["y", name, "y"])
    _ = await run(folders, terminal, capture, FakeFinisher(), people: people)
    #expect(terminal.said.contains(asksAgain))
    #expect(capture.starts == 1)
    #expect(people.noted.isEmpty)
}

@Test func aPipeIsAskedNothingAndRecordsNothing() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let people = Asked(.deny([name]))
    #expect(await run(folders, FakeTerminal(["y", name, "y"], interactive: false), capture, FakeFinisher(), people: people) == 1)
    #expect(capture.starts == 0)
    #expect(people.asked.isEmpty)
}

@Test func theNamesGivenAreAskedAboutBeforeRecording() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let people = Asked(.allow)
    _ = await run(folders, FakeTerminal(["y", "\(name), Ana ,"]), capture, FakeFinisher(), people: people)
    #expect(people.asked == [[name, "Ana"]])
    #expect(capture.starts == 1)
}

/// A number is a name brain can hold, and a yes or no word means nobody only when nothing else is said.
@Test(arguments: [("+1 555 0100", ["+1 555 0100"]), ("Ana Example, No", ["Ana Example", "No"])])
func everyOneNamedIsAskedAbout(_ answer: String, _ names: [String]) async throws {
    let folders = try Folders()
    let people = Asked(.allow)
    _ = await run(folders, FakeTerminal(["y", answer]), FakeCapture(), FakeFinisher(), people: people)
    #expect(people.asked == [names])
}

@Test func aCallWithNoNamesAsksNothing() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let people = Asked(.deny([name]))
    _ = await run(folders, FakeTerminal(["y", ""]), capture, FakeFinisher(), people: people)
    #expect(people.asked.isEmpty)
    #expect(capture.starts == 1)
}

private let asksNever = "Who asked never to be recorded? Full names, comma separated. Press Enter if it was only about this call: "

@Test func whoAskedNeverToBeRecordedIsKept() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["n", "\(name), Ana Example"])
    let people = Asked(.allow)
    #expect(await run(folders, terminal, capture, FakeFinisher(), people: people) == 0)
    #expect(terminal.said.contains(asksNever))
    #expect(people.noted == [[name, "Ana Example"]])
    #expect(terminal.said.contains("brain will remember that \(name), Ana Example asked not to be recorded."))
    #expect(capture.starts == 0)
    #expect(folders.sessions.isEmpty)
}

@Test(arguments: [["n", ""], ["n"], ["n", " , "], ["n", "no"], ["n", "Yes, ?"], ["n", "none"], ["n", "Nobody, no one"]])
func nothingIsKeptUnlessSomeoneIsNamed(_ answers: [String]) async throws {
    let folders = try Folders()
    let people = Asked(.allow)
    #expect(await run(folders, FakeTerminal(answers), FakeCapture(), FakeFinisher(), people: people) == 0)
    #expect(people.noted.isEmpty)
}

@Test func aNoThatCouldNotBeKeptSaysSo() async throws {
    let folders = try Folders()
    let terminal = FakeTerminal(["n", name])
    #expect(await run(folders, terminal, FakeCapture(), FakeFinisher(), people: Asked(.allow, keeps: false)) == 1)
    #expect(terminal.said.contains("brain could not keep that, so ask again before any later call with them."))
}

@Test func withNoBrainToAskANamedCallIsNotRecorded() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let people = BrainPeople(brain: nil) { _ in throw CocoaError(.fileNoSuchFile) }
    #expect(await run(folders, FakeTerminal(["y", name]), capture, FakeFinisher(), people: people) == 1)
    #expect(capture.starts == 0)
}

@Test func consentIsStampedOnceNothingIsLeftToAsk() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let clock = Clock()
    let asked = clock.now()
    let terminal = FakeTerminal(["y", name, "y"])
    terminal.onAsk = { if $0.hasSuffix("[y/N] ") { clock.advance(30) } }
    _ = await run(folders, terminal, capture, FakeFinisher(), people: Asked(.deny([name])), clock: clock)
    #expect(try #require(capture.atStart).consentAt == asked + 60)
}
