import Testing

@testable import MeetCore

@Test func silenceIsNotHeardAndAToneIs() {
    #expect(heard([0, 0.001, 0.002]) == false)
    #expect(heard([0, 0.2]) == true)
}

@Test func aGapIsPaddedAndAnEarlyBufferIsNot() {
    #expect(padFrames(expected: 10, arrived: 12.5, rate: 16000) == 40000)
    #expect(padFrames(expected: 10, arrived: 9.9, rate: 16000) == 0)
}

/// A buffer a few milliseconds late is jitter, and padding it would put a click in the track.
@Test func jitterIsNotPadded() {
    #expect(padFrames(expected: 10, arrived: 10.02, rate: 16000) == 0)
}
