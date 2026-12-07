import Foundation
import Testing

@testable import MeetCore

private func test(_ capture: FakeCapture, audible: Bool = true, played: PlayCount = PlayCount()) async -> Verdict {
    await testSystemAudio(
        capture: capture, outputAudible: { audible }, playSound: { played.bump() }, pause: { _ in })
}

final class PlayCount: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func bump() { lock.withLock { n += 1 } }
    var count: Int { lock.withLock { n } }
}

@Test func aHeardSoundIsGranted() async {
    let capture = FakeCapture()
    capture.events = [.level(.them, 0.5)]
    let played = PlayCount()
    #expect(await test(capture, played: played) == .granted)
    #expect(played.count == 1)
    #expect(capture.stops == 1)
}

@Test func silenceWithTheSoundOnIsNotHeard() async {
    let capture = FakeCapture()
    capture.events = [.level(.them, 0)]
    #expect(await test(capture) == .notHeard)
}

@Test func silenceWithTheSoundOffIsNotDenied() async {
    let capture = FakeCapture()
    let played = PlayCount()
    #expect(await test(capture, audible: false, played: played) == .soundOff)
    #expect(played.count == 0)
    #expect(capture.starts == 0)
}

@Test func aHeardMicNeverCountsAsSystemAudio() async {
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.9), .level(.them, 0)]
    #expect(await test(capture) == .notHeard)
}

@Test func theTestLeavesNoAudioBehind() async throws {
    let capture = FakeCapture()
    capture.events = [.level(.them, 0.5)]
    _ = await test(capture)
    let folder = try #require(capture.folder)
    #expect(!FileManager.default.fileExists(atPath: folder.path))
}

@Test func everyPermissionHasItsOwnPane() {
    let panes = Permission.allCases.map(\.pane.absoluteString)
    #expect(Set(panes).count == Permission.allCases.count)
    #expect(Permission.microphone.pane.absoluteString.hasSuffix("?Privacy_Microphone"))
    #expect(Permission.systemAudio.pane.absoluteString.hasSuffix("?Privacy_AudioCapture"))
}

@Test func noPermissionWordsNameATerminal() {
    for permission in Permission.allCases {
        #expect(!permission.name.lowercased().contains("terminal"))
        #expect(!permission.missing(holder: "brain").lowercased().contains("terminal"))
    }
}

@Test func aSilentThemSideNamesSystemAudioRecordingNotThisTerminal() async {
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.4), .level(.them, 0)]
    let terminal = FakeTerminal(key: nil)
    _ = await check(terminal: terminal, capture: capture, playSound: {}, pause: { _ in })
    #expect(terminal.everything.contains(Permission.systemAudio.missing(holder: "brain")))
    #expect(!terminal.everything.contains(Permission.microphone.missing(holder: "brain")))
    #expect(!terminal.everything.lowercased().contains("this terminal"))
}

/// Source scan: nothing resets or writes the privacy database.
@Test func noCodeTouchesTheTccDatabase() throws {
    let sources = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("Sources")
    let files = try #require(FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil))
    for case let file as URL in files where file.pathExtension == "swift" {
        let text = try String(contentsOf: file, encoding: .utf8)
        #expect(!text.contains("tccutil"), "\(file.lastPathComponent)")
        #expect(!text.contains("TCC.db"), "\(file.lastPathComponent)")
    }
}

private let askedForYourSide = "Record just your side for now? [y/N] "

@Test func aMissingMicrophoneStopsTheCallAndOpensItsPane() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let fake = FakePermissions()
    fake.mic = .denied
    let terminal = FakeTerminal(["y", ""])
    #expect(await record(env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now) == 1)
    #expect(capture.starts == 0)
    #expect(fake.opened == [.microphone])
    #expect(terminal.said.contains(Permission.microphone.missing(holder: "brain")))
    #expect(!terminal.everything.contains("agreed to being recorded"))
}

@Test func aNotDeterminedMicrophoneIsAskedBeforeTheTest() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let fake = FakePermissions()
    fake.mic = .notDetermined
    fake.answer = .denied
    let terminal = FakeTerminal(["y", ""])
    #expect(await record(env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now) == 1)
    #expect(fake.requests == 1)
    #expect(fake.tests == 0)
    #expect(fake.opened == [.microphone])
}

@Test func aTestThatCouldNotRunBlamesNoPermission() async throws {
    let folders = try Folders()
    let fake = FakePermissions()
    fake.verdict = .couldNotTest
    let terminal = FakeTerminal(["n", "y", ""])
    _ = await record(env: folders.env, terminal: terminal, capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    #expect(fake.opened.isEmpty)
    #expect(!terminal.said.contains(Permission.systemAudio.missing(holder: "brain")))
    #expect(terminal.everything.contains("could not run"))
}

@Test func aFailedStartOrSoundIsNotAVerdictOnThePermission() async {
    let broken = FakeCapture()
    broken.fails = true
    #expect(await test(broken) == .couldNotTest)
    struct NoPlayer: Error {}
    let capture = FakeCapture()
    capture.events = [.level(.them, 0)]
    let verdict = await testSystemAudio(capture: capture, outputAudible: { true }, playSound: { throw NoPlayer() }, pause: { _ in })
    #expect(verdict == .couldNotTest)
    #expect(capture.stops == 1)
}

@Test func aNotDeterminedMicrophoneGoesOn() async throws {
    let folders = try Folders()
    let capture = FakeCapture()
    let fake = FakePermissions()
    fake.mic = .notDetermined
    _ = await record(env: folders.env, terminal: FakeTerminal(["y", ""]), capture: capture, finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now, tick: .milliseconds(5))
    #expect(capture.starts == 1)
    #expect(fake.opened.isEmpty)
}

@Test(arguments: [Verdict.notHeard, .soundOff])
func aSystemAudioNotHeardOffersYourSideOnly(_ verdict: Verdict) async throws {
    for (answer, starts) in [("y", 1), ("n", 0)] {
        let folders = try Folders()
        let capture = FakeCapture()
        let fake = FakePermissions()
        fake.verdict = verdict
        let terminal = FakeTerminal([answer, "y", ""])
        _ = await record(env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now, tick: .milliseconds(5))
        #expect(terminal.said.contains(Permission.systemAudio.missing(holder: "brain")) == (verdict == .notHeard))
        #expect(terminal.said.contains(askedForYourSide))
        #expect(fake.opened == (verdict == .notHeard ? [.systemAudio] : []))
        #expect(capture.starts == starts)
    }
}

@Test func aFreshStampSkipsTheTest() async throws {
    let folders = try Folders()
    let fake = FakePermissions()
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    #expect(fake.tests == 1)
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    #expect(fake.tests == 1)
}

@Test func aStampFromAnotherBuildRunsTheTestAgain() async throws {
    let folders = try Folders()
    let fake = FakePermissions()
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    fake.build = "build-2"
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    #expect(fake.tests == 2)
}

@Test func aFailedTestWritesNoStamp() async throws {
    let folders = try Folders()
    let fake = FakePermissions()
    fake.verdict = .notHeard
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    #expect(fake.tests == 2)
}

private func kept(_ events: [CaptureEvent]) async throws -> (Folders, Session) {
    let folders = try Folders()
    let capture = FakeCapture()
    capture.events = events
    _ = await record(
        env: folders.env, terminal: FakeTerminal(["y", ""], key: .keep), capture: capture, finisher: FakeFinisher(),
        permissions: FakePermissions().permissions, now: Clock().now, tick: .milliseconds(5))
    let folder = folders.env.work.appendingPathComponent(try #require(folders.sessions.first))
    return (folders, try Session.read(folder))
}

@Test func aSideNeverHeardIsNamedInTheNote() async throws {
    let (_, session) = try await kept([.level(.you, 0.4), .level(.them, 0)])
    #expect(session.unheard == [.them])
    let text = note(session, lines: [])
    #expect(text.contains("unheard: [them]"))
    #expect(text.contains("Nothing was heard from them, so this note holds only your side."))
}

@Test func aCallHeardOnBothSidesHasNoWarning() async throws {
    let (_, session) = try await kept([.level(.you, 0.4), .level(.them, 0.4)])
    #expect(session.unheard == [])
    let text = note(session, lines: [])
    #expect(!text.contains("unheard"))
    #expect(!text.contains("so this note holds only"))
}

@Test func aCallWithNothingHeardSaysNeitherSide() async throws {
    let (_, session) = try await kept([])
    #expect(session.unheard == [.you, .them])
    #expect(note(session, lines: []).contains("Nothing was heard from either side."))
}

@Test func anOldSessionFileStillReads() throws {
    let json = #"{"started":0,"consentAt":0,"me":"robin","with":[],"notes":"/n"}"#
    let session = try JSONDecoder().decode(Session.self, from: Data(json.utf8))
    #expect(session.unheard == nil)
    #expect(!note(session, lines: []).contains("unheard"))
}

@Test func aSilentSideIsToldItsFixOnce() async throws {
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.4)]
    let terminal = FakeTerminal(["y", ""], key: nil)
    let ticks = PlayCount()
    terminal.onStatus = { _, terminal in
        clock.advance(16)
        ticks.bump()
        if ticks.count >= 4 { terminal.press(.stop) }
    }
    _ = await record(
        env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), permissions: FakePermissions().permissions,
        now: clock.now, tick: .milliseconds(5))
    #expect(terminal.said.filter { $0 == Permission.systemAudio.quiet(holder: "brain") }.count == 1)
    #expect(!terminal.said.contains(Permission.systemAudio.missing(holder: "brain")))
}

@Test func aSideHeardEarlierIsNotToldToFixAPermission() async throws {
    let folders = try Folders()
    let clock = Clock()
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.4), .level(.them, 0.4)]
    let terminal = FakeTerminal(["y", ""], key: nil)
    let ticks = PlayCount()
    terminal.onStatus = { _, terminal in
        clock.advance(16)
        ticks.bump()
        if ticks.count >= 4 { terminal.press(.stop) }
    }
    _ = await record(
        env: folders.env, terminal: terminal, capture: capture, finisher: FakeFinisher(), permissions: FakePermissions().permissions,
        now: clock.now, tick: .milliseconds(5))
    #expect(terminal.everything.contains("them silent: no device"))
    #expect(!terminal.said.contains(Permission.systemAudio.quiet(holder: "brain")))
}

@Test func aTerminalRunNamesTheTerminalNotBrain() async throws {
    let folders = try Folders()
    let fake = FakePermissions()
    fake.holder = "Rex"
    fake.verdict = .notHeard
    let terminal = FakeTerminal(["n"])
    _ = await record(env: folders.env, terminal: terminal, capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: Clock().now)
    #expect(terminal.said.contains(Permission.systemAudio.missing(holder: "Rex")))
    #expect(terminal.everything.contains("switch Rex on"))
    #expect(!terminal.everything.contains("switch brain on"))
    #expect(Panel(permission: .systemAudio, alreadyGranted: false, holder: "Rex").steps[0] == "Drag Rex into System Audio Recording")
}

@Test func aSilentYouSideDoesNotBlameThePermission() async {
    let capture = FakeCapture()
    capture.events = [.level(.you, 0), .level(.them, 0.4)]
    let terminal = FakeTerminal(key: nil)
    _ = await check(terminal: terminal, capture: capture, playSound: {}, pause: { _ in })
    #expect(!terminal.everything.contains("switch brain on"))
}

@Test func aMutedOutputStopsACheckBeforeItRecords() async {
    let capture = FakeCapture()
    let terminal = FakeTerminal(key: nil)
    #expect(await check(terminal: terminal, capture: capture, outputAudible: { false }, playSound: {}, pause: { _ in }) == 1)
    #expect(capture.starts == 0)
    #expect(terminal.everything.contains("Your sound is off"))
}

@Test func aStampOlderThanAWeekRunsTheTestAgain() async throws {
    let folders = try Folders()
    let fake = FakePermissions()
    let clock = Clock()
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: clock.now)
    clock.advance(6 * 86400)
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: clock.now)
    #expect(fake.tests == 1)
    clock.advance(2 * 86400)
    _ = await record(env: folders.env, terminal: FakeTerminal(["n"]), capture: FakeCapture(), finisher: FakeFinisher(), permissions: fake.permissions, now: clock.now)
    #expect(fake.tests == 2)
}

@Test func anInterruptedTestsAudioIsSweptNextTime() async throws {
    let temporary = FileManager.default.temporaryDirectory
    let old = temporary.appendingPathComponent("brain-meet-test-\(UUID().uuidString)")
    let fresh = temporary.appendingPathComponent("brain-meet-check-\(UUID().uuidString)")
    for folder in [old, fresh] {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data("audio".utf8).write(to: folder.appendingPathComponent("them.caf"))
    }
    try FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-7200)], ofItemAtPath: old.path)
    let capture = FakeCapture()
    capture.events = [.level(.them, 0.5)]
    _ = await test(capture)
    #expect(!FileManager.default.fileExists(atPath: old.path))
    #expect(FileManager.default.fileExists(atPath: fresh.path))
    try? FileManager.default.removeItem(at: fresh)
}

@Test func fullDiskAccessIsARowInTheTable() {
    #expect(Permission.allCases.count == 3)
    #expect(Permission.fullDiskAccess.pane.absoluteString.hasSuffix("?Privacy_AllFiles"))
    #expect(Permission.recording == [.microphone, .systemAudio])
    #expect(Permission.callNotes == [.fullDiskAccess])
    for permission in Permission.allCases {
        #expect(!permission.name.isEmpty && !permission.steps(holder: "brain").isEmpty)
        #expect(permission.missing(holder: "brain").contains("brain") && permission.quiet(holder: "brain").contains("brain"))
        var panel = Panel(permission: permission, alreadyGranted: false, holder: "brain")
        #expect(!panel.status.isEmpty)
        _ = panel.begin(at: Date())
        #expect(!panel.status.isEmpty)
        panel.finish(.notHeard)
        #expect(panel.status.contains("brain"))
        #expect(Panel(permission: permission, alreadyGranted: true, holder: "brain").status.contains("brain"))
    }
}

@Test func aSqliteHeaderReadsAsGranted() throws {
    let store = try FakeStore()
    store.add(media: "MEDIA-1")
    #expect(readsNotesHeader(store.root))
}

@Test func aHeaderReadErrorReadsAsNotGranted() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("no-notes-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    #expect(!readsNotesHeader(folder))
    try Data("not a database at all".utf8).write(to: folder.appendingPathComponent("NoteStore.sqlite"))
    #expect(!readsNotesHeader(folder))
    try Data("SQLite format 3\0".utf8).write(to: folder.appendingPathComponent("NoteStore.sqlite"))
    try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: folder.appendingPathComponent("NoteStore.sqlite").path)
    #expect(!readsNotesHeader(folder))
}
