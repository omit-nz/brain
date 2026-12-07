import Foundation
import Testing

@testable import MeetCore

@Suite struct CallNoteTests {
    private let zone = TimeZone(identifier: "Pacific/Auckland")!
    private let started = Date(timeIntervalSince1970: 1_796_000_000)

    private func facts(number: String? = "+64215550100", with: [String] = ["Ana Example"]) -> CallFacts {
        CallFacts(id8: "ab12cd34", started: started, minutes: 6, number: number, with: with)
    }

    private let said = [Line(speaker: "Robin", start: 3, text: "I'll send it Friday."), Line(speaker: "Ana Example", start: 65, text: "Great.")]

    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("notes-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    @Test func theNoteHasEveryFieldTheLayerNeeds() {
        let text = callNote(facts(), lines: said, timeZone: zone)
        for field in [
            "kind: history", "visibility: private", "source: call", "route: ios-native", "call: ab12cd34", "direction: unknown",
            "number: \"+64215550100\"", "with: [\"Ana Example\"]", "started: 2026-11-30T", "+13:00", "minutes: 6", "speakers: 2",
        ] { #expect(text.contains(field), "\(field)") }
    }

    @Test func consentAndAskedNameTheIphoneNoticeNotMeetsQuestion() {
        let text = callNote(facts(), lines: said, timeZone: zone)
        #expect(text.contains("consent: \"the iPhone's own recording notice"))
        #expect(text.contains("brain did not ask"))
        #expect(text.contains("asked: \"iPhone call recording notice, played by Apple\""))
        #expect(!text.contains(consentLine))
    }

    @Test func anUnresolvedNoteHasNoNumberAndAnEmptyWith() {
        let text = callNote(facts(number: nil, with: []), lines: said, timeZone: zone)
        #expect(!text.contains("number:"))
        #expect(text.contains("with: []"))
    }

    @Test func everyLineHasASpeaker() {
        let text = callNote(facts(), lines: said, timeZone: zone)
        #expect(text.contains("**Robin** (0:03): I'll send it Friday."))
        #expect(text.contains("**Ana Example** (1:05): Great."))
    }

    @Test func aCallWithNoSpeechSaysNothingWasHeard() {
        #expect(callNote(facts(), lines: [], timeZone: zone).hasSuffix("Nothing was heard.\n"))
    }

    @Test func theIdIsEightHexDigitsOfTheMediaRowAndStable() {
        #expect(callID(mediaID: "MEDIA-1") == callID(mediaID: "MEDIA-1"))
        #expect(callID(mediaID: "MEDIA-1") != callID(mediaID: "MEDIA-2"))
        #expect(callID(mediaID: "MEDIA-1").count == 8)
    }

    @Test func aNoteIsPublishedOnceEvenIfTheZoneChanges() throws {
        let notes = try folder()
        let first = callName(started: started, id8: "ab12cd34", timeZone: zone)
        _ = try publishCall("one", name: first, into: notes)
        let moved = callName(started: started, id8: "ab12cd34", timeZone: TimeZone(identifier: "America/Los_Angeles")!)
        #expect(moved != first)
        #expect(existingCall("ab12cd34", in: [notes])?.lastPathComponent == first)
    }

    @Test func aSecondPublishOfTheSameNameFails() throws {
        let notes = try folder()
        _ = try publishCall("one", name: "a-call-ab12cd34.md", into: notes)
        #expect(throws: NoteExists()) { try publishCall("two", name: "a-call-ab12cd34.md", into: notes) }
        #expect(try String(contentsOf: notes.appendingPathComponent("a-call-ab12cd34.md"), encoding: .utf8) == "one")
    }

    @Test func thePublishedNoteIsWholeAndNothingIsLeftInTheWritingFolder() throws {
        let notes = try folder()
        let url = try publishCall("whole", name: "n-call-00000000.md", into: notes)
        #expect(try String(contentsOf: url, encoding: .utf8) == "whole")
        #expect(try FileManager.default.contentsOfDirectory(atPath: notes.appendingPathComponent(".writing").path).isEmpty)
        #expect(try FileManager.default.contentsOfDirectory(atPath: notes.path).filter { !$0.hasPrefix(".") } == ["n-call-00000000.md"])
    }

    @Test func aVolumeWithoutExclusiveRenameWaitsAndWritesNothing() throws {
        let notes = try folder()
        #expect(throws: CannotPublishWhole()) {
            try publishCall("x", name: "n-call-00000000.md", into: notes, rename: { _, _ in errno = ENOTSUP; return -1 })
        }
        #expect(existingCall("00000000", in: [notes]) == nil)
        #expect(try FileManager.default.contentsOfDirectory(atPath: notes.appendingPathComponent(".writing").path).isEmpty)
    }

    @Test func aStaleFileInTheWritingFolderIsSweptAndAFreshOneIsNot() throws {
        let notes = try folder()
        let writing = notes.appendingPathComponent(".writing")
        try FileManager.default.createDirectory(at: writing, withIntermediateDirectories: true)
        let stale = writing.appendingPathComponent("stale"), fresh = writing.appendingPathComponent("fresh")
        for file in [stale, fresh] { try Data("x".utf8).write(to: file) }
        try FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-700)], ofItemAtPath: stale.path)
        _ = try publishCall("one", name: "n-call-00000000.md", into: notes)
        #expect(!FileManager.default.fileExists(atPath: stale.path))
        #expect(FileManager.default.fileExists(atPath: fresh.path))
    }
}
