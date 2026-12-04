import AVFoundation
import Foundation
import Testing

@testable import MeetCore

@Suite struct CallsTracksTests {
    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("split-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    @Test func trackZeroIsYou() async throws {
        let out = try folder()
        let movie = out.appendingPathComponent("call.mov")
        try await makeTwoTrackMovie(at: movie, you: 0.8, them: 0.0)
        let infos = try await AVTrackSplitter().split(movie, into: out)
        #expect(infos.count == 2)
        #expect(infos[youTrack].peak > 0.3)
        #expect(infos[1].peak < 0.01)
        #expect(try AVAudioFile(forReading: out.appendingPathComponent("you.caf")).length > 0)
        #expect(FileManager.default.fileExists(atPath: out.appendingPathComponent("them.caf").path))
    }

    @Test func lengthsAreReported() async throws {
        let out = try folder()
        let movie = out.appendingPathComponent("call.mov")
        try await makeTwoTrackMovie(at: movie, you: 0.5, them: 0.5, seconds: 2)
        let infos = try await AVTrackSplitter().split(movie, into: out)
        #expect(abs(infos[0].seconds - 2) < 0.2 && abs(infos[1].seconds - 2) < 0.2)
    }

    @Test func aSilentTrackReportsAPeakUnderTheFloor() async throws {
        let out = try folder()
        let movie = out.appendingPathComponent("call.mov")
        try await makeTwoTrackMovie(at: movie, you: 0, them: 0)
        let infos = try await AVTrackSplitter().split(movie, into: out)
        #expect(infos.allSatisfy { $0.peak <= 0.01 })
    }

    @Test func aFileWithoutTwoTracksWritesNoFiles() async throws {
        let out = try folder()
        let movie = out.appendingPathComponent("one.m4a")
        let format = AVAudioFormat(standardFormatWithSampleRate: 44100, channels: 1)!
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4410)!
        buffer.frameLength = 4410
        do {
            let file = try AVAudioFile(forWriting: movie, settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 44100, AVNumberOfChannelsKey: 1])
            try file.write(from: buffer)
        }
        let infos = try await AVTrackSplitter().split(movie, into: out)
        #expect(infos.count == 1)
        #expect(!FileManager.default.fileExists(atPath: out.appendingPathComponent("you.caf").path))
    }

    @Test func aStereoTrackIsMeasuredOnBothChannels() async throws {
        let out = try folder()
        let movie = out.appendingPathComponent("call.mov")
        try await makeTwoTrackMovie(at: movie, you: 0.8, them: 0.0, rightOnly: true)
        let infos = try await AVTrackSplitter().split(movie, into: out)
        #expect(infos[youTrack].peak > 0.3)
    }
}
