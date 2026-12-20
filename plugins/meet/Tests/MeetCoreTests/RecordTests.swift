import Foundation
import Testing

@testable import MeetCore

private let name = "Zebedee Quill"
private let line = "Say this to them: \"Mind if I record this? It's for my notes, and my AI assistant helps me write them up.\""
private let consent = "Has everyone on the call agreed to being recorded? [y/N] "
private let who = "Who else is on the call? (names, comma separated, or Enter) "

private func run(_ folders: Folders, _ terminal: FakeTerminal, _ capture: FakeCapture, _ finisher: FakeFinisher, clock: Clock = Clock()) async -> Int32 {
    await record(env: folders.env, terminal: terminal, capture: capture, finisher: finisher, source: nil, people: nil, now: clock.now, steady: seconds(clock), tick: .milliseconds(5))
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

/// A steady clock that runs with the test's.
func seconds(_ clock: Clock) -> @Sendable () -> TimeInterval {
    { clock.now().timeIntervalSinceReferenceDate }
}

private let question = "Is this call on the consent source? [y/n] "
private let asked = "Not recording: a guest asked."
private struct Offline: Error {}

/// A consent source that answers each read with the next of `answers`, the last one for good. Nil is
/// a source that cannot be reached.
private final class Answers: ConsentSource, @unchecked Sendable {
    private let lock = NSLock()
    private var answers: [(clean: Bool, why: Why?)?]
    private let clock: Clock
    private(set) var reads = 0
    /// Runs as each read is answered, with how many have been.
    var answered: @Sendable (Int) -> Void = { _ in }

    init(_ clock: Clock, _ answers: [(clean: Bool, why: Why?)?]) {
        self.clock = clock
        self.answers = answers
    }

    func read() async throws -> Reading {
        let (count, answer) = lock.withLock {
            reads += 1
            return (reads, answers.count > 1 ? answers.removeFirst() : answers[0])
        }
        defer { answered(count) }
        guard let answer else { throw Offline() }
        let room: String? = answer.why == .noneLive ? nil : "r1"
        return Reading(
            asOf: clock.now(), presenceAt: clock.now(), marginMs: 6000, room: room, hold: false, clean: answer.clean,
            why: answer.why, guests: [])
    }

    func post(room: String?, state: State, reason: Reason?, kept: Kept?) async {}
}

private let clean: (clean: Bool, why: Why?) = (true, nil)
private let nobody: (clean: Bool, why: Why?) = (false, .noneLive)

private func run(
    _ folders: Folders, _ terminal: Terminal, _ capture: Capture, _ finisher: Finisher,
    _ answers: [(clean: Bool, why: Why?)?], clock: Clock = Clock()
) async -> Int32 {
    await record(
        env: folders.env, terminal: terminal, capture: capture, finisher: finisher, source: Answers(clock, answers), people: nil,
        now: clock.now, steady: seconds(clock), tick: .milliseconds(5))
}

@Test func `a hand run is refused before anything is asked while a guest has not agreed`() async throws {
    for why: Why? in [.guestDeclined, .unknown, .multiple, nil] {
        let folders = try Folders()
        try folders.left("20261203-080000", started: Clock().now() - 100)
        let capture = FakeCapture()
        let terminal = FakeTerminal(["y", "y", ""])
        #expect(await run(folders, terminal, capture, FakeFinisher(), [(false, why)]) == 1)
        #expect(terminal.said == [asked], "\(why.map(\.rawValue) ?? "no why")")
        #expect(capture.starts == 0)
        #expect(folders.sessions.contains("20261203-080000"))
    }
}

@Test func `a hand run goes on only while nobody is on a meet call`() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", ""])
    #expect(await run(folders, terminal, capture, FakeFinisher(), [nobody]) == 0)
    #expect(capture.starts == 1)
    #expect(terminal.said.first == line)
}

/// A call that is clean now may not be by its end, and only watch follows it guest by guest.
@Test func `a hand run is refused while a meet call is on, clean as it is`() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", ""])
    #expect(await run(folders, terminal, capture, FakeFinisher(), [clean]) == 1)
    #expect(capture.starts == 0)
    #expect(terminal.said == ["Not recording: a meet call is on, and only brain meet watch records one."])
}

@Test func `an unreachable source asks one question, and only a no goes on`() async throws {
    for (answers, starts) in [(["n", "y", ""], 1), (["N", "y", ""], 1), (["y", "y", ""], 0), (["", "y", ""], 0), (["nope", "y", ""], 0), ([], 0)] {
        let folders = try Folders()
        let capture = FakeCapture()
        let terminal = FakeTerminal(answers)
        let code = await run(folders, terminal, capture, FakeFinisher(), [nil])
        #expect(capture.starts == starts, "\(answers)")
        #expect(code == (starts == 1 ? 0 : 1))
        #expect(terminal.said.first == question)
        #expect(terminal.said.filter { $0 == question }.count == 1)
        if starts == 0 { #expect(terminal.said == [question, "Not recording: the consent check could not be reached."]) }
    }
}

@Test func `a read too old to use counts as unreachable`() async throws {
    let folders = try Folders()
    let terminal = FakeTerminal(["y"])
    let stale = Clock()
    let clock = Clock()
    clock.advance(60)
    let code = await record(
        env: folders.env, terminal: terminal, capture: FakeCapture(), finisher: FakeFinisher(),
        source: Answers(stale, [clean]), people: nil, now: clock.now, steady: seconds(clock), tick: .milliseconds(5))
    #expect(code == 1)
    #expect(terminal.said.first == question)
}

/// A call a watch was recording when it was killed, and a source that now says a guest who had left
/// by then does not agree.
private struct Withdrawn: ConsentSource {
    let clock: Clock

    func read() async throws -> Reading {
        Reading(
            asOf: clock.now(), presenceAt: clock.now(), marginMs: 6000, room: "r1", hold: false, clean: true, why: nil,
            guests: [Seat(pid: "b", ok: false, here: false, label: nil)])
    }

    func post(room: String?, state: State, reason: Reason?, kept: Kept?) async {}
}

@Test func `a hand run cuts a killed watch session by the read it just made`() async throws {
    let folders = try Folders()
    let clock = Clock()
    let started = clock.now() - 100
    let folder = try folders.left("20261203-080000", started: started)
    var session = try Session.read(folder)
    var watched = Watched(room: "r1", cleanUntil: started + 30)
    watched.firstSeen = ["a": started, "b": started + 10]
    session.watched = watched
    session.youOffset = 0
    try session.save(folder)
    try writeAudio(folder.appendingPathComponent("you.caf"), seconds: 40)
    var env = folders.env
    env.held = folders.root.appendingPathComponent("held")
    // The call it speaks of is live, so the hand run is refused, and what was said is still acted on.
    let capture = FakeCapture()
    #expect(await record(
        env: env, terminal: FakeTerminal(["y", "y", ""]), capture: capture, finisher: FakeFinisher(),
        source: Withdrawn(clock: clock), people: nil, now: clock.now, steady: seconds(clock), tick: .milliseconds(5)) == 1)
    #expect(capture.starts == 0)
    let cut = try Session.read(folder)
    #expect(cut.ended == started + 4)
    #expect(cut.watched?.stop == .guestDeclined)
}

@Test func `a hand run refuses while watch holds the marker`() async throws {
    let folders = try Folders()
    try folders.left("20261203-080000", started: Clock().now() - 100)
    let watching = recordingLock(in: folders.env.work)
    #expect(watching != nil)
    let capture = FakeCapture()
    let terminal = FakeTerminal(["y", "y", ""])
    let source = Answers(Clock(), [clean])
    let code = await record(
        env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), source: source, people: nil,
        now: Clock().now, steady: seconds(Clock()), tick: .milliseconds(5))
    #expect(code == 1)
    #expect(terminal.said == ["A call is already being recorded on this computer, so this does not start."])
    #expect(capture.starts == 0 && source.reads == 0)
    withExtendedLifetime(watching) {}
}

/// A second of real audio on both sides, which a cut can be made in.
private final class Audible: Capture, Sendable {
    func start(you: URL, them: URL, events: @escaping @Sendable (CaptureEvent) -> Void) async throws -> TimeInterval {
        for (side, track) in [(Side.you, you), (Side.them, them)] {
            try writeAudio(track, seconds: 1)
            events(.started(side, offset: 0))
        }
        return 0
    }

    func stop() async {}
}

/// Notes, at each question and each write up, whether a watch could start recording.
private final class Probe: Terminal, Finisher, @unchecked Sendable {
    private let lock = NSLock()
    let terminal: FakeTerminal
    let finisher = FakeFinisher()
    let work: URL
    let clock = Clock()
    private(set) var seen: [String] = []

    init(_ answers: [String], _ work: URL) {
        terminal = FakeTerminal(answers, key: nil)
        self.work = work
    }

    private func note(_ what: String) {
        let free = recordingLock(in: work) != nil
        lock.withLock { seen.append("\(what) \(free ? "free" : "held")") }
    }

    var interactive: Bool { true }
    func say(_ line: String) { terminal.say(line) }
    func ask(_ prompt: String) -> String? {
        note("question")
        return terminal.ask(prompt)
    }
    func status(_ line: String) {}
    func keys() -> AsyncStream<Key> {
        note("recording")
        return terminal.keys()
    }
    func stopListening() { terminal.stopListening() }

    func finish(_ folder: URL, _ session: Session) async throws -> URL {
        note("write up")
        return try await finisher.finish(folder, session)
    }
}

@Test func `a hand run keeps a watch from recording while it asks and records, not while it transcribes`() async throws {
    let folders = try Folders()
    try folders.left("20261203-080000", started: Clock().now() - 100)
    let probe = Probe(["y", "y", ""], folders.env.work)
    let (clock, terminal, source) = (probe.clock, probe.terminal, Answers(probe.clock, [nobody]))
    // Two seconds go by with each read, and Enter comes some twenty into the call.
    source.answered = { count in
        clock.advance(2)
        if count >= 12 { terminal.press(.stop) }
    }
    #expect(
        await record(
            env: folders.env, terminal: probe, capture: Audible(), finisher: probe, source: source, people: nil, now: clock.now,
            steady: seconds(clock), tick: .milliseconds(5), poll: .milliseconds(1)) == 0)
    #expect(probe.seen == ["question held", "write up free", "question held", "question held", "recording held", "write up free"])
}

@Test func `after an old recording is written up the source is asked again`() async throws {
    let folders = try Folders()
    try folders.left("20261203-080000", started: Clock().now() - 100)
    let capture = FakeCapture()
    let finisher = FakeFinisher()
    let terminal = FakeTerminal(["y", "y", ""])
    #expect(await run(folders, terminal, capture, finisher, [nobody, (false, .guestDeclined)]) == 1)
    #expect(finisher.finished.count == 1)
    #expect(capture.starts == 0)
    #expect(terminal.said.last == asked)
}

/// Answers as told, and keeps the names it was asked about.
private final class Asked: People, @unchecked Sendable {
    private let lock = NSLock()
    private var seen: [[String]] = []
    let verdict: Verdict
    init(_ verdict: Verdict) { self.verdict = verdict }
    var asked: [[String]] { lock.withLock { seen } }
    func mayRecord(_ guests: [Seat]) async -> Verdict {
        lock.withLock { seen.append(guests.compactMap(\.label)) }
        return verdict
    }
    func noteDecline(room: String, name: String) async -> Bool { true }
}

private func hand(_ people: Asked, _ answers: [String]) async throws -> (Int32, FakeCapture, FakeTerminal, Folders) {
    let folders = try Folders()
    let (capture, terminal, clock) = (FakeCapture(), FakeTerminal(answers), Clock())
    let code = await record(
        env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), source: nil, people: people,
        now: clock.now, steady: seconds(clock), tick: .milliseconds(5))
    return (code, capture, terminal, folders)
}

@Test func aHandRunWithADeclinedGuestRecordsNothing() async throws {
    let (code, capture, terminal, folders) = try await hand(Asked(.deny(["0"])), ["y", "\(name), Ana"])
    #expect(code == 0)
    #expect(capture.starts == 0)
    #expect(folders.sessions.isEmpty)
    #expect(terminal.said.contains("Not recording: someone on this call asked not to be recorded."))
}

@Test func aHandRunWhoseCheckFailsRecordsNothingAndSaysSo() async throws {
    let (code, capture, terminal, folders) = try await hand(Asked(.failed), ["y", name])
    #expect(code == 1)
    #expect(capture.starts == 0)
    #expect(folders.sessions.isEmpty)
    #expect(terminal.said.contains("Not recording: brain could not check whether someone on this call asked not to be recorded."))
}

@Test func aHandRunWithEveryGuestAllowedRecords() async throws {
    let (_, capture, _, _) = try await hand(Asked(.allow), ["y", name])
    #expect(capture.starts == 1)
}

@Test func aHandRunAsksByTheNamesItWasGiven() async throws {
    let people = Asked(.allow)
    _ = try await hand(people, ["y", "\(name), Ana ,"])
    #expect(people.asked == [[name, "Ana"]])
}

@Test func aHandRunWithNoGuestNamesAsksNothing() async throws {
    let people = Asked(.deny(["0"]))
    let (_, capture, _, _) = try await hand(people, ["y", ""])
    #expect(people.asked.isEmpty)
    #expect(capture.starts == 1)
}
