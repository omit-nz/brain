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
        #expect(!permission.missing.lowercased().contains("terminal"))
    }
}

@Test func aSilentThemSideNamesSystemAudioRecordingNotThisTerminal() async {
    let capture = FakeCapture()
    capture.events = [.level(.you, 0.4), .level(.them, 0)]
    let terminal = FakeTerminal(key: nil)
    _ = await check(terminal: terminal, capture: capture, playSound: {}, pause: { _ in })
    #expect(terminal.everything.contains(Permission.systemAudio.missing))
    #expect(!terminal.everything.contains(Permission.microphone.missing))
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
