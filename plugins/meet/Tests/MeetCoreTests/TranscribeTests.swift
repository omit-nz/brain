import Foundation
import Testing

@testable import MeetCore

struct Deaf: Error {}

@Test func transcribe_arguments_and_pcm_framing_parse() {
    #expect(Mode(arguments: []) == .record)
    #expect(Mode(arguments: ["check"]) == .check)
    #expect(Mode(arguments: ["retry"]) == .retry)
    #expect(Mode(arguments: ["drop"]) == .drop)
    #expect(Mode(arguments: ["transcribe"]) == .transcribe(locale: "en_NZ"))
    #expect(Mode(arguments: ["transcribe", "en_AU"]) == .transcribe(locale: "en_AU"))
    #expect(Mode(arguments: ["transcribe", "mi"]) == .transcribe(locale: "mi"))
    for wrong in [
        [""], ["record"], ["Transcribe"], ["transcribe", "x"], ["transcribe", "en-AU"],
        ["transcribe", "en_au"], ["transcribe", "en_NZ", "x"], ["retry", "drop"],
    ] {
        #expect(Mode(arguments: wrong) == nil, "\(wrong)")
    }
    // Signed, two bytes each, the low one first.
    #expect(samples(Data([1, 0, 254, 255, 0, 1, 0, 128])) == [1, -2, 256, -32768])
    // A slice's indices do not start at zero.
    #expect(samples(Data([9, 1, 0]).dropFirst()) == [1])
    #expect(samples(Data()) == [])
    #expect(samples(Data([1, 0, 2])) == nil)
}

@Test func transcribe_says_words_only_when_it_has_heard_them() async {
    var heard: [[Int16]] = []
    let said = await transcribe(Data([1, 0])) { samples in
        heard.append(samples)
        return "the heron is late"
    }
    #expect(said == Transcribed(said: "the heron is late", code: 0))
    #expect(heard == [[1]])

    // The engine never returns from audio with no frames, so it is not asked.
    for (pcm, code) in [(Data(), Int32(0)), (Data([1]), 1)] {
        let none = await transcribe(pcm) { _ in
            Issue.record("asked")
            return "made up"
        }
        #expect(none == Transcribed(said: "", code: code))
    }

    let failed = await transcribe(Data([1, 0])) { _ in throw Deaf() }
    #expect(failed == Transcribed(said: "", code: 1))
}

@Test func aDeadlineEndsARunWhenItsTimeIsUpAndNotBefore() {
    let ended = DispatchSemaphore(value: 0)
    deadline(.seconds(3600)) { ended.signal() }
    #expect(ended.wait(timeout: .now() + .milliseconds(200)) == .timedOut)
    deadline(.milliseconds(1)) { ended.signal() }
    #expect(ended.wait(timeout: .now() + 20) == .success)
}
