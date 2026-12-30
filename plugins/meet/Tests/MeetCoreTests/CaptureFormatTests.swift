import AVFoundation
import Testing

@testable import MeetCore

/// A headset with its microphone on: 24,000 frames a second come in while the tap still says 48,000.
@Test func aSecondAtTheDeviceRateIsASecondOfSound() throws {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("rate-\(UUID().uuidString).caf")
    defer { try? FileManager.default.removeItem(at: url) }
    // Held, since its description points into it.
    let tap = try #require(AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: true))
    var delivered = captureFormat(tap: tap.streamDescription.pointee, deviceRate: 24_000)
    let format = try #require(AVAudioFormat(streamDescription: &delivered))
    let buffer = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 240))
    buffer.frameLength = 240
    for sample in 0..<480 { buffer.floatChannelData![0][sample] = 0.5 }
    let track = try TrackWriter(url, side: .them, zero: 0) { _ in }
    for number in 0..<100 { track.write(buffer, hostTime: AVAudioTime.hostTime(forSeconds: 100 + Double(number) * 0.01)) }
    track.close()

    let file = try AVAudioFile(forReading: url)
    let read = try #require(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)))
    try file.read(into: read)
    // Filled silence is exactly zero, so what is left is the sound that came in.
    let sound = (0..<Int(read.frameLength)).count { abs(read.floatChannelData![0][$0]) > 0.1 }
    #expect(sound > 15_000, "\(sound) of 16,000")
}
