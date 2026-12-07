import Foundation
import Testing

@testable import MeetCore

private let mine = "+64215550100", theirs = "+64215550123", other = "+64215550199"

/// One pass's world: a fake Notes, fake tracks and speech, a person store, and three folders.
private final class World: @unchecked Sendable {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent("calls-\(UUID().uuidString)")
    let clock = Clock()
    let source = FakeSource()
    let splitter = FakeSplitter()
    let speech = FakeSpeech()
    let people = FakePeople()
    var aiEnabled = true
    var work: URL { root.appendingPathComponent("work") }
    var readable: URL { root.appendingPathComponent("vault/meetings") }
    var held: URL { root.appendingPathComponent("held") }
    let zone = TimeZone(identifier: "Pacific/Auckland")!

    init() {
        try? FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        people.answers[mine] = PersonAnswer(isSelf: true, name: "Robin")
        people.answers[theirs] = PersonAnswer(name: "Ana Example")
    }

    deinit { try? FileManager.default.removeItem(at: root) }

    @discardableResult
    func record(_ media: String = "MEDIA-1", numbers: [String] = [mine, theirs], ago: TimeInterval = 600, duration: TimeInterval = 60) -> Recording {
        let file = root.appendingPathComponent("\(media).MOV")
        try? Data("movie".utf8).write(to: file)
        let recording = Recording(mediaID: media, created: clock.now().addingTimeInterval(-ago), duration: duration, file: file, numbers: numbers)
        source.set(source.currentRecordings + [recording])
        return recording
    }

    var version = "1"

    func pass() -> CallsPass {
        CallsPass(
            source: source, splitter: splitter, transcriber: speech, people: people, work: work, readable: readable, held: held,
            aiEnabled: aiEnabled, me: "Robin", timeZone: zone, version: version, now: { [clock] in clock.now() })
    }

    @discardableResult
    func run() async throws -> [String: CallState] { try await pass().run() }

    func notes(in folder: URL) -> [String] { ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).filter { $0.hasSuffix(".md") } }
    func audio(of media: String) -> [String] {
        let dir = work.appendingPathComponent("calls/\(callID(mediaID: media))")
        return ((try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []).filter { $0.hasSuffix(".mov") || $0.hasSuffix(".caf") }
    }
}

extension FakeSource {
    var currentRecordings: [Recording] { (try? recordings()) ?? [] }
}

@Suite struct CallsPassTests {
    @Test func aResolvedPersonWithAiAllowedGoesToMeetings() async throws {
        let w = World()
        w.record()
        let states = try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
        #expect(w.notes(in: w.held).isEmpty)
        guard case .written(let path, let far, _, _)? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not written"); return }
        #expect(far == [theirs])
        let text = try String(contentsOfFile: path, encoding: .utf8)
        #expect(text.contains("with: [\"Ana Example\"]") && text.contains("**Robin** (0:03): I'll send it Friday.") && text.contains("**Ana Example** (0:08): Thanks."))
        #expect(w.audio(of: "MEDIA-1").isEmpty)
    }

    @Test func aSecondPassWritesNothing() async throws {
        let w = World()
        w.record()
        try await w.run()
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aCrashAfterPublishDoesNotWriteTwice() async throws {
        let w = World()
        let rec = w.record()
        try await w.run()
        // The state was lost in the crash; the note is on disk.
        try FileManager.default.removeItem(at: w.work.appendingPathComponent("calls/\(callID(mediaID: rec.mediaID))/state.json"))
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func anUnreadablePeopleAnswerWaitsAndWritesNothingAndCopiesNothing() async throws {
        let w = World()
        w.record()
        w.people.unreadable = true
        let states = try await w.run()
        guard case .waiting(let reason, _)? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not waiting"); return }
        #expect(reason == "consent unreadable")
        #expect(w.notes(in: w.readable).isEmpty && w.notes(in: w.held).isEmpty)
        #expect(w.audio(of: "MEDIA-1").isEmpty)
        w.people.unreadable = false
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func theSelfsOwnNumberIsDropped() async throws {
        let w = World()
        w.record(numbers: [theirs, mine])
        try await w.run()
        let text = try String(contentsOf: w.readable.appendingPathComponent(w.notes(in: w.readable)[0]), encoding: .utf8)
        #expect(text.contains("number: \"\(theirs)\""))
        #expect(!text.contains("number: \"\(mine)\""))
    }

    @Test func twoOtherNumbersAreUnresolvedAndHeld() async throws {
        let w = World()
        w.record(numbers: [mine, theirs, other])
        try await w.run()
        #expect(w.notes(in: w.readable).isEmpty)
        let text = try String(contentsOf: w.held.appendingPathComponent(w.notes(in: w.held)[0]), encoding: .utf8)
        #expect(!text.contains("number:") && text.contains("with: []"))
    }

    @Test func anUnresolvedNumberIsHeld() async throws {
        let w = World()
        w.record(numbers: [mine])
        try await w.run()
        #expect(w.notes(in: w.held).count == 1 && w.notes(in: w.readable).isEmpty)
    }

    @Test func aNameIsNeverGuessedFromANumber() async throws {
        let w = World()
        w.people.answers[theirs] = PersonAnswer(found: false)
        w.record()
        try await w.run()
        let text = try String(contentsOf: w.held.appendingPathComponent(w.notes(in: w.held)[0]), encoding: .utf8)
        #expect(text.contains("with: []") && text.contains("**\(theirs)** (0:08)"))
    }

    @Test func anAiDenyGoesToTheHeldFolder() async throws {
        let w = World()
        w.people.answers[theirs] = PersonAnswer(name: nil, aiAllowed: false)
        w.record()
        try await w.run()
        #expect(w.notes(in: w.held).count == 1 && w.notes(in: w.readable).isEmpty)
        let text = try String(contentsOf: w.held.appendingPathComponent(w.notes(in: w.held)[0]), encoding: .utf8)
        #expect(text.contains("with: []"))
    }

    @Test func aiOffIsHeld() async throws {
        let w = World()
        w.aiEnabled = false
        w.record()
        try await w.run()
        #expect(w.notes(in: w.held).count == 1 && w.notes(in: w.readable).isEmpty)
        let text = try String(contentsOf: w.held.appendingPathComponent(w.notes(in: w.held)[0]), encoding: .utf8)
        #expect(text.contains("with: [\"Ana Example\"]") && text.contains("**Ana Example**"))
    }

    @Test func aRecordDenyWritesNoNoteAndDeletesTheAudioCopy() async throws {
        let w = World()
        w.people.answers[theirs] = PersonAnswer(recordAllowed: false)
        w.record()
        let states = try await w.run()
        #expect(states[callID(mediaID: "MEDIA-1")] == .declined)
        #expect(w.notes(in: w.readable).isEmpty && w.notes(in: w.held).isEmpty)
        #expect(w.audio(of: "MEDIA-1").isEmpty)
    }

    @Test func aNoRecordedAfterTheCallStillStopsIt() async throws {
        let w = World()
        w.splitter.infos = [TrackInfo(seconds: 60, peak: 0), TrackInfo(seconds: 60, peak: 0)]
        w.record()
        try await w.run()
        #expect(!w.audio(of: "MEDIA-1").isEmpty)
        w.people.answers[theirs] = PersonAnswer(recordAllowed: false)
        let states = try await w.run()
        #expect(states[callID(mediaID: "MEDIA-1")] == .declined)
        #expect(w.audio(of: "MEDIA-1").isEmpty)
    }

    @Test func twoNotesForOneCallMakeOneCallNote() async throws {
        let w = World()
        w.record("MEDIA-A", ago: 600)
        w.record("MEDIA-B", ago: 540, duration: 61)
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
        #expect(w.pass().state(callID(mediaID: "MEDIA-B")) == .duplicate)
    }

    @Test func twoCallsToTheSamePersonAnHourApartAreTwoNotes() async throws {
        let w = World()
        w.record("MEDIA-A", ago: 4200)
        w.record("MEDIA-B", ago: 600)
        try await w.run()
        #expect(w.notes(in: w.readable).count == 2)
    }

    @Test func threeTracksBecomeUnreadable() async throws {
        let w = World()
        w.splitter.infos = Array(repeating: TrackInfo(seconds: 60, peak: 0.5), count: 3)
        w.record()
        let states = try await w.run()
        #expect(states[callID(mediaID: "MEDIA-1")] == .unreadable("the recording has 3 audio tracks, not two"))
        #expect(w.notes(in: w.readable).isEmpty)
    }

    @Test func tracksThatDisagreeBecomeUnreadable() async throws {
        let w = World()
        w.splitter.infos = [TrackInfo(seconds: 60, peak: 0.5), TrackInfo(seconds: 30, peak: 0.5)]
        w.record()
        let states = try await w.run()
        guard case .unreadable? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not unreadable"); return }
        #expect(w.notes(in: w.readable).isEmpty)
    }

    @Test func aSilentStandInWaitsThenTheRealFileIsWrittenUnderTheSameKey() async throws {
        let w = World()
        w.splitter.infos = [TrackInfo(seconds: 60, peak: 0), TrackInfo(seconds: 60, peak: 0)]
        w.record()
        var states = try await w.run()
        guard case .waiting("still syncing", _)? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not waiting"); return }
        w.splitter.infos = [TrackInfo(seconds: 60, peak: 0.5), TrackInfo(seconds: 60, peak: 0.5)]
        states = try await w.run()
        guard case .written? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not written"); return }
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aSilentStandInAfterADayIsUnreadable() async throws {
        let w = World()
        w.splitter.infos = [TrackInfo(seconds: 60, peak: 0), TrackInfo(seconds: 60, peak: 0)]
        w.record(ago: 90_000)
        let states = try await w.run()
        #expect(states[callID(mediaID: "MEDIA-1")] == .unreadable("silent"))
    }

    @Test func aWaitingKeyOlderThanSevenDaysIsDroppedWithItsAudio() async throws {
        let w = World()
        w.splitter.infos = [TrackInfo(seconds: 60, peak: 0), TrackInfo(seconds: 60, peak: 0)]
        w.record(ago: 600)
        try await w.run()
        w.clock.advance(8 * 86400)
        let states = try await w.run()
        guard case .unreadable? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not dropped"); return }
        #expect(w.audio(of: "MEDIA-1").isEmpty)
    }

    @Test func bothTracksAreTranscribedAsEnNZ() async throws {
        let w = World()
        w.record()
        try await w.run()
        #expect(Set(w.speech.requests.map(\.file)) == ["you.caf", "them.caf"])
        #expect(w.speech.requests.allSatisfy { $0.locale == "en_NZ" })
    }

    @Test func trackZeroIsYou() async throws {
        let w = World()
        w.speech.says = ["you.caf": [Heard(text: "mine", start: 1, end: 2)], "them.caf": [Heard(text: "theirs", start: 5, end: 6)]]
        w.record()
        try await w.run()
        let text = try String(contentsOf: w.readable.appendingPathComponent(w.notes(in: w.readable)[0]), encoding: .utf8)
        #expect(text.contains("**Robin** (0:01): mine") && text.contains("**Ana Example** (0:05): theirs"))
    }

    @Test func everyLineHasASpeaker() async throws {
        let w = World()
        w.record()
        try await w.run()
        let text = try String(contentsOf: w.readable.appendingPathComponent(w.notes(in: w.readable)[0]), encoding: .utf8)
        let body = text.components(separatedBy: "\n\n").filter { $0.contains("): ") }
        #expect(!body.isEmpty && body.allSatisfy { $0.hasPrefix("**") })
    }

    @Test func anIdleDatabaseIsNotCopied() async throws {
        let w = World()
        w.record()
        try await w.run()
        let copies = w.source.copies
        try await w.run()
        #expect(w.source.copies == copies)
    }

    @Test func aWaitingKeyIsRetriedEvenWhenTheDatabaseIsIdle() async throws {
        let w = World()
        w.record()
        w.people.unreadable = true
        try await w.run()
        w.people.unreadable = false
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aTornCopyOnOnePassDoesNotBreakThePoll() async throws {
        let w = World()
        w.record()
        w.source.failNext([SchemaChanged(reason: "the copy of the Notes database would not open")])
        try await w.run()
        try await w.run()
        #expect(callsBroken(work: w.work) == nil)
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aMissingColumnOnThreePassesWritesOneBrokenFile() async throws {
        let w = World()
        w.record()
        w.source.failNext(Array(repeating: SchemaChanged(reason: "the Notes database has no column ZFOLDER"), count: 3))
        for _ in 0..<2 { try await w.run() }
        #expect(callsBroken(work: w.work) == nil)
        try await w.run()
        let broken = try #require(callsBroken(work: w.work))
        #expect(broken.message == "brain cannot read call recordings on this Mac any more. Nothing was written. Reason: the Notes database has no column ZFOLDER.")
        #expect(w.notes(in: w.readable).isEmpty)
    }

    @Test func differentReasonsDoNotAddUp() async throws {
        let w = World()
        w.source.failNext([SchemaChanged(reason: "a"), SchemaChanged(reason: "b"), SchemaChanged(reason: "a")])
        for _ in 0..<3 { try await w.run() }
        #expect(callsBroken(work: w.work) == nil)
    }

    @Test func brokenStopsThePollButAHandRunTriesAgain() async throws {
        let w = World()
        w.record()
        w.source.failNext(Array(repeating: SchemaChanged(reason: "x"), count: 3))
        for _ in 0..<3 { try await w.run() }
        let copies = w.source.copies
        try await w.run()
        #expect(w.source.copies == copies)
        let fixed = try await w.pass().run(retryBroken: true)
        #expect(w.source.copies == copies + 1 && fixed.count == 1)
        #expect(callsBroken(work: w.work) == nil)
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aHandRunThatFailsAgainKeepsItBroken() async throws {
        let w = World()
        w.source.failNext(Array(repeating: SchemaChanged(reason: "x"), count: 4))
        for _ in 0..<3 { try await w.run() }
        _ = try await w.pass().run(retryBroken: true)
        #expect(callsBroken(work: w.work)?.reason == "x")
    }

    @Test func aFailureBelowThreeIsNamedAsTrouble() async throws {
        let w = World()
        w.source.failNext([SchemaChanged(reason: "torn")])
        try await w.run()
        #expect(callsTrouble(work: w.work) == "torn")
        try await w.run()
        #expect(callsTrouble(work: w.work) == nil)
    }

    @Test func aNewBrainVersionStartsThePollAgain() async throws {
        let w = World()
        w.record()
        w.source.failNext(Array(repeating: SchemaChanged(reason: "x"), count: 3))
        for _ in 0..<3 { try await w.run() }
        w.version = "2"
        try await w.run()
        #expect(callsBroken(work: w.work) == nil)
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aStandInThatSyncsToTheRealFileIsReadAgain() async throws {
        let w = World()
        w.splitter.byContent = { $0 == Data("silent".utf8) ? [TrackInfo(seconds: 60, peak: 0), TrackInfo(seconds: 60, peak: 0)] : [TrackInfo(seconds: 60, peak: 0.5), TrackInfo(seconds: 60, peak: 0.5)] }
        let rec = w.record()
        try Data("silent".utf8).write(to: rec.file)
        var states = try await w.run()
        guard case .waiting("still syncing", _)? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not waiting"); return }
        try Data("loud".utf8).write(to: rec.file)
        w.source.fingerprintValue = "2"
        states = try await w.run()
        guard case .written? = states[callID(mediaID: "MEDIA-1")] else { Issue.record("not written"); return }
    }

    @Test func aCrashAfterPublishStillDeduplicatesTheTwin() async throws {
        let w = World()
        let first = w.record("MEDIA-A", ago: 600)
        try await w.run()
        try FileManager.default.removeItem(at: w.work.appendingPathComponent("calls/\(callID(mediaID: first.mediaID))/state.json"))
        w.record("MEDIA-B", ago: 540, duration: 61)
        w.source.fingerprintValue = "2"
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func aTwinStampedAtTheEndOfALongCallIsTheSameCall() async throws {
        let w = World()
        w.splitter.infos = [TrackInfo(seconds: 360, peak: 0.5), TrackInfo(seconds: 360, peak: 0.5)]
        w.record("MEDIA-A", ago: 3600, duration: 360)
        w.record("MEDIA-B", ago: 3240, duration: 360)
        try await w.run()
        #expect(w.notes(in: w.readable).count == 1)
    }

    @Test func twoCallsWithAWithheldNumberTenSecondsApartAreOneCall() async throws {
        let w = World()
        w.record("MEDIA-A", numbers: [mine], ago: 600)
        w.record("MEDIA-B", numbers: [mine], ago: 590)
        try await w.run()
        #expect(w.notes(in: w.held).count == 1)
    }

    @Test func aChangedPassNamesOnlyTheCallsItChanged() async throws {
        let w = World()
        w.record("MEDIA-A")
        #expect(try await w.run().count == 1)
        w.record("MEDIA-B", ago: 7200)
        w.source.fingerprintValue = "2"
        #expect(try await w.run().keys.sorted() == [callID(mediaID: "MEDIA-B")])
    }

    @Test func anUnreadableCallIsReportedByThePassThatSettlesIt() async throws {
        let w = World()
        w.splitter.infos = Array(repeating: TrackInfo(seconds: 60, peak: 0.5), count: 3)
        w.record()
        let changed = try await w.run()
        #expect(changed[callID(mediaID: "MEDIA-1")] == .unreadable("the recording has 3 audio tracks, not two"))
        w.source.fingerprintValue = "2"
        #expect(try await w.run().isEmpty)
    }
}
