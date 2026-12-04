import Testing

@testable import MeetCore

private struct Refused: Error {}
private struct NoMicrophone: Error {}

@Test func aRefusedVoiceProcessingStartsThePlainTap() throws {
    var tried: [Bool] = []
    try withPlainFallback { voiceProcessing in
        tried.append(voiceProcessing)
        if voiceProcessing { throw Refused() }
    }
    #expect(tried == [true, false])
}

@Test func voiceProcessingThatWorksIsNotFollowedByAPlainTap() throws {
    var tried: [Bool] = []
    try withPlainFallback { tried.append($0) }
    #expect(tried == [true])
}

@Test func whenThePlainTapFailsTooItsErrorIsTheOneThatSurfaces() {
    #expect(throws: NoMicrophone.self) {
        try withPlainFallback { voiceProcessing in throw voiceProcessing ? Refused() : NoMicrophone() }
    }
}
