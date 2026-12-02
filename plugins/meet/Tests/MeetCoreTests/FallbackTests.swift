import Testing

@testable import MeetCore

private struct Refused: Error {}

@Test func aRefusedVoiceProcessingStartsThePlainTap() throws {
    var tried: [Bool] = []
    let started = try withPlainFallback { voiceProcessing -> String in
        tried.append(voiceProcessing)
        if voiceProcessing { throw Refused() }
        return "plain"
    }
    #expect(started == "plain")
    #expect(tried == [true, false])
}

@Test func voiceProcessingThatWorksIsNotFollowedByAPlainTap() throws {
    var tried: [Bool] = []
    _ = try withPlainFallback { voiceProcessing in tried.append(voiceProcessing) }
    #expect(tried == [true])
}

@Test func aPlainTapThatFailsToo() {
    #expect(throws: Refused.self) { try withPlainFallback { _ in throw Refused() } }
}
