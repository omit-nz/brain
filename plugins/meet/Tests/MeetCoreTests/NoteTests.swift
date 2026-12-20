import AVFoundation
import Foundation
import Testing

@testable import MeetCore

private let auckland = TimeZone(identifier: "Pacific/Auckland")!
/// 2 December 2026 14:00:00 in Auckland.
private let started = Date(timeIntervalSince1970: 1_796_173_200)

private func session(_ notes: URL, with: [String] = ["Ana"]) -> Session {
    var session = Session(started: started, consentAt: started - 19, me: "riley", with: with, notes: notes.path)
    session.ended = started + 32 * 60
    session.youOffset = 0
    session.themOffset = 0
    return session
}

/// Records what it was asked for, and says what a test gives it.
private final class FakeTranscriber: Transcriber, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var asked: [String] = []
    var heard: [String: [Heard]] = [:]
    var fails = false

    func transcribe(_ audio: URL, locale: Locale) async throws -> [Heard] {
        lock.withLock { asked.append("\(audio.lastPathComponent) \(locale.identifier)") }
        if fails { throw CocoaError(.fileReadCorruptFile) }
        return heard[audio.lastPathComponent] ?? []
    }
}

private final class FakeDiariser: Diariser, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var asked: [String] = []
    var found: [Turn] = []

    func turns(_ audio: URL) async throws -> [Turn] {
        lock.withLock { asked.append(audio.lastPathComponent) }
        return found
    }
}

/// A track of synthetic silence, `frames` long.
private func track(_ url: URL, frames: AVAudioFrameCount) throws {
    let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16000, AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false]
    let file = try AVAudioFile(forWriting: url, settings: settings)
    if frames > 0 {
        let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames)!
        buffer.frameLength = frames
        try file.write(from: buffer)
    }
    file.close()
}

/// A track of a steady tone, `frames` long.
private func tone(_ url: URL, frames: AVAudioFrameCount) throws {
    let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16000, AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false]
    let file = try AVAudioFile(forWriting: url, settings: settings)
    let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames)!
    buffer.frameLength = frames
    for frame in 0..<Int(frames) { buffer.floatChannelData![0][frame] = 0.5 }
    try file.write(from: buffer)
    file.close()
}

private func folders() throws -> (Folders, URL) {
    let folders = try Folders()
    let session = folders.env.work.appendingPathComponent("s")
    try FileManager.default.createDirectory(at: session, withIntermediateDirectories: true)
    try writeAudio(session.appendingPathComponent("you.caf"), seconds: 0.1)
    try writeAudio(session.appendingPathComponent("them.caf"), seconds: 0.1)
    return (folders, session)
}

@Test func theNoteReadsAsTheSpecShowsIt() throws {
    let text = note(
        session(URL(fileURLWithPath: "/n")),
        lines: [Line(speaker: "riley", start: 0, text: "hello"), Line(speaker: "Ana", start: 67, text: "hi")], timeZone: auckland)
    #expect(text == """
        ---
        kind: history
        visibility: private
        started: 2026-12-02T14:00:00+13:00
        minutes: 32
        consent: "confirmed by riley at 2026-12-02T13:59:41+13:00, before recording started"
        asked: "Mind if I record this? It's for my notes, and my AI assistant helps me write them up."
        with: ["Ana"]
        speakers: 2
        ---

        # Meeting, 2 December 2026 14:00

        **riley** (0:00): hello

        **Ana** (1:07): hi

        """)
}

@Test func aSilentCallSaysSo() {
    let text = note(session(URL(fileURLWithPath: "/n"), with: []), lines: [], timeZone: auckland)
    #expect(text.contains("with: []\nspeakers: 0\n"))
    #expect(text.hasSuffix("Nothing was heard.\n"))
}

@Test(arguments: [
    ([Side.them], "unheard: [them]", "Nothing was heard from them, so this note holds only your side."),
    ([Side.you], "unheard: [you]", "Nothing was heard from you, so this note holds only their side."),
    ([Side.you, .them], "unheard: [you, them]", "Nothing was heard from either side."),
])
func aSideNeverHeardIsNamed(_ unheard: [Side], _ field: String, _ warning: String) {
    var call = session(URL(fileURLWithPath: "/n"))
    call.unheard = unheard
    let text = note(call, lines: [Line(speaker: "riley", start: 0, text: "hello")], timeZone: auckland)
    #expect(text.contains("\nspeakers: 1\n\(field)\n---\n"))
    #expect(text.contains("\n\n\(warning)\n\n**riley**"))
}

@Test func hostileNamesAreEscapedOnOneLine() {
    let text = note(session(URL(fileURLWithPath: "/n"), with: ["A \"B\": [C]", "x\r\ny\\"]), lines: [], timeZone: auckland)
    #expect(text.contains("\nwith: [\"A \\\"B\\\": [C]\", \"x y\\\\\"]\n"))
}

@Test func aSecondNoteInTheMinuteGetsASuffix() throws {
    let (folders, _) = try folders()
    let first = try writeNote("one", started: started, into: folders.env.notes, timeZone: auckland)
    let second = try writeNote("two", started: started, into: folders.env.notes, timeZone: auckland)
    #expect(first.lastPathComponent == "2026-12-02-1400-meeting.md")
    #expect(second.lastPathComponent == "2026-12-02-1400-meeting-2.md")
    #expect(try String(contentsOf: first, encoding: .utf8) == "one")
    let mode = try FileManager.default.attributesOfItem(atPath: first.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
}

@Test func eachSideIsHeardInItsOwnEnglish() async throws {
    let (folders, folder) = try folders()
    let transcriber = FakeTranscriber()
    transcriber.heard = ["you.caf": [Heard(text: "hello", start: 0, end: 1)], "them.caf": [Heard(text: "hi", start: 2, end: 3)]]
    let diariser = FakeDiariser()
    diariser.found = [Turn(speaker: "A", start: 2, end: 3)]
    let written = try await Engines(transcriber: transcriber, diariser: diariser, timeZone: auckland).finish(folder, session(folders.env.notes))
    #expect(transcriber.asked.sorted() == ["them.caf en_US", "you.caf en_NZ"])
    #expect(diariser.asked == ["them.caf"])
    let text = try String(contentsOf: written, encoding: .utf8)
    #expect(text.contains("**riley** (0:00): hello\n\n**Ana** (0:02): hi\n"))
    // Both tracks are quiet, and both were transcribed: neither side went unheard.
    #expect(!text.contains("unheard") && !text.contains("Nothing was heard"))
}

@Test func anEmptyTrackReachesNeitherEngine() async throws {
    let (folders, folder) = try folders()
    try writeAudio(folder.appendingPathComponent("them.caf"), seconds: 0)
    try FileManager.default.removeItem(at: folder.appendingPathComponent("you.caf"))
    let transcriber = FakeTranscriber()
    let diariser = FakeDiariser()
    _ = try await Engines(transcriber: transcriber, diariser: diariser, timeZone: auckland).finish(folder, session(folders.env.notes))
    #expect(transcriber.asked.isEmpty)
    #expect(diariser.asked.isEmpty)
}

@Test func aFailedTrackWritesNoNote() async throws {
    let (folders, folder) = try folders()
    let transcriber = FakeTranscriber()
    transcriber.fails = true
    await #expect(throws: (any Error).self) {
        try await Engines(transcriber: transcriber, diariser: FakeDiariser(), timeZone: auckland).finish(folder, session(folders.env.notes))
    }
    #expect(try FileManager.default.contentsOfDirectory(atPath: folders.env.notes.path).isEmpty)
}

@Test func retryWritesWhereTheCallWasChosen() async throws {
    let (folders, folder) = try folders()
    let chosen = folders.root.appendingPathComponent("chosen")
    try FileManager.default.createDirectory(at: chosen, withIntermediateDirectories: true)
    try session(chosen).save(folder)
    let finisher = Engines(transcriber: FakeTranscriber(), diariser: FakeDiariser(), timeZone: auckland)
    #expect(await retry(env: folders.env, terminal: FakeTerminal(), finisher: finisher) == 0)
    #expect(try FileManager.default.contentsOfDirectory(atPath: chosen.path).count == 1)
    #expect(try FileManager.default.contentsOfDirectory(atPath: folders.env.notes.path).isEmpty)
}

@Test func aNotesFolderWhoseParentIsGoneKeepsTheAudio() async throws {
    let (folders, folder) = try folders()
    try session(folders.root.appendingPathComponent("moved/meetings")).save(folder)
    let finisher = Engines(transcriber: FakeTranscriber(), diariser: FakeDiariser(), timeZone: auckland)
    let terminal = FakeTerminal()
    #expect(await retry(env: folders.env, terminal: terminal, finisher: finisher) == 1)
    #expect(terminal.everything.contains("is gone"))
    #expect(folders.sessions == ["s"])
}

/// A call `brain meet watch` recorded, ended the way `stop` says.
private func watchedSession(_ stop: Stop? = nil) -> Session {
    var session = Session(started: started, consentAt: started, me: "riley", with: [], notes: "/n")
    var watched = Watched(room: "roomzzz", cleanUntil: started + 32 * 60 + 3)
    watched.firstSeen = ["pidaaa": started, "pidbbb": started + 60]
    watched.halted = stop
    session.watched = watched
    session.ended = watched.keepUntil
    return session
}

@Test func `watch note has source meet, no with names, the consent line and no asked line`() {
    let text = note(watchedSession(), lines: [Line(speaker: "riley", start: 0, text: "hello")], timeZone: auckland)
    #expect(text == """
        ---
        kind: history
        visibility: private
        source: meet
        started: 2026-12-02T14:00:00+13:00
        minutes: 32
        consent: "every guest chose 'That's fine, join' before admission; checked every 2 seconds, last at 14:32:03"
        guests: 2
        with: []
        speakers: 1
        ---

        # Meeting, 2 December 2026 14:00

        **riley** (0:00): hello

        """)
}

@Test func `a guest stop says a guest asked not to be recorded and never a name`() {
    let text = note(watchedSession(.guestDeclined), lines: [], timeZone: auckland)
    #expect(text.contains("\n# Meeting, 2 December 2026 14:00\n\nRecording stopped at 14:31 because a guest asked not to be recorded. What came before was kept.\n\nNothing was heard.\n"))
    for secret in ["pidaaa", "pidbbb", "roomzzz"] { #expect(!text.contains(secret)) }
}

@Test func `an unreachable stop says the consent check could not be reached`() {
    let wanted: [(Stop, String)] = [
        (.unreachable, "because the consent check could not be reached."),
        (.unknown, "because a guest could not be matched."),
        (.multiple, "because two calls were live at once."),
    ]
    for (stop, why) in wanted {
        let text = note(watchedSession(stop), lines: [], timeZone: auckland)
        #expect(text.contains("Recording stopped at 14:31 \(why) What came before was kept.\n"), "\(stop)")
    }
    #expect(!note(watchedSession(), lines: [], timeZone: auckland).contains("Recording stopped"))
}

@Test func aCallThatDiedNamesTheSideItNeverHeard() async throws {
    let (folders, folder) = try folders()
    try tone(folder.appendingPathComponent("you.caf"), frames: 1600)
    let written = try await Engines(transcriber: FakeTranscriber(), diariser: FakeDiariser(), timeZone: auckland).finish(folder, session(folders.env.notes))
    #expect(try String(contentsOf: written, encoding: .utf8).contains("\nunheard: [them]\n"))
}

@Test func aSessionThatSaysWhatItHeardIsNotReadAgain() async throws {
    let (folders, folder) = try folders()
    var call = session(folders.env.notes)
    call.unheard = []
    let written = try await Engines(transcriber: FakeTranscriber(), diariser: FakeDiariser(), timeZone: auckland).finish(folder, call)
    #expect(!(try String(contentsOf: written, encoding: .utf8)).contains("unheard"))
}
