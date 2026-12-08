import Testing

@testable import MeetCore

private struct Refused: Error {}
private struct NoMicrophone: Error {}

@Test func aRefusedVoiceProcessingStartsThePlainTapAndIsReported() throws {
    var tried: [Bool] = []
    let refused = try withPlainFallback { voiceProcessing in
        tried.append(voiceProcessing)
        if voiceProcessing { throw Refused() }
    }
    #expect(tried == [true, false])
    #expect(refused is Refused)
}

@Test func voiceProcessingThatWorksIsNotFollowedByAPlainTap() throws {
    var tried: [Bool] = []
    let refused = try withPlainFallback { tried.append($0) }
    #expect(tried == [true])
    #expect(refused == nil)
}

/// A device that is gone fails both starts. A revival retries every second, so a refusal reported
/// before the plain tap started would repeat, and blame voice processing for a missing device.
@Test func whenThePlainTapFailsTooOnlyItsErrorSurfaces() {
    var refused: Error?
    #expect(throws: NoMicrophone.self) {
        refused = try withPlainFallback { voiceProcessing in throw voiceProcessing ? Refused() : NoMicrophone() }
    }
    #expect(refused == nil)
}
