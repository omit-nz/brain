import CoreAudio
import Testing

@testable import MeetCore

/// With the output device in it, a headset or voice processing adds a second stream, which cannot be
/// read, and a headset's microphone lowers the rate under the format the tap tells.
@Test func theCaptureDeviceIsTheTapAlone() throws {
    let tap = UUID()
    let device = captureDevice(tap: tap)
    #expect(device[kAudioAggregateDeviceMainSubDeviceKey] == nil)
    #expect(device[kAudioAggregateDeviceSubDeviceListKey] == nil)
    let taps = try #require(device[kAudioAggregateDeviceTapListKey] as? [[String: Any]])
    #expect(taps.map { $0[kAudioSubTapUIDKey] as? String } == [tap.uuidString])
}
