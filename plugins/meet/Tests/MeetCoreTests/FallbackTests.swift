import Testing

@testable import MeetCore

private struct Refused: Error {}
private struct NoMicrophone: Error {}

@Test func aRefusedVoiceProcessingStartsThePlainTapAndIsReported() throws {
    var tried: [Bool] = []
    var reported: [Error] = []
    try withPlainFallback(refused: { reported.append($0) }) { voiceProcessing in
        tried.append(voiceProcessing)
        if voiceProcessing { throw Refused() }
    }
    #expect(tried == [true, false])
    #expect(reported.count == 1)
    #expect(reported.first is Refused)
}

@Test func voiceProcessingThatWorksIsNotFollowedByAPlainTap() throws {
    var tried: [Bool] = []
    var reported: [Error] = []
    try withPlainFallback(refused: { reported.append($0) }) { tried.append($0) }
    #expect(tried == [true])
    #expect(reported.isEmpty)
}

/// A device that is gone fails both starts. A revival retries every second, so a refusal reported
/// before the plain tap started would repeat, and blame voice processing for a missing device.
@Test func whenThePlainTapFailsTooOnlyItsErrorSurfaces() {
    var reported: [Error] = []
    #expect(throws: NoMicrophone.self) {
        try withPlainFallback(refused: { reported.append($0) }) { voiceProcessing in
            throw voiceProcessing ? Refused() : NoMicrophone()
        }
    }
    #expect(reported.isEmpty)
}
