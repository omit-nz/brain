import AVFoundation
import FluidAudio
import Foundation
import MeetCore
import Speech

struct NoEnglish: LocalizedError {
    var errorDescription: String? { "this Mac has no on-device transcriber for English" }
}

/// Apple's on-device transcriber. Its assets are the system's and install on first use. Started
/// from the omit iPhone app.
struct AppleTranscriber: Transcriber {
    private func module(_ locale: Locale) async throws -> SpeechTranscriber {
        guard let supported = await SpeechTranscriber.supportedLocale(equivalentTo: locale) else { throw NoEnglish() }
        return SpeechTranscriber(locale: supported, transcriptionOptions: [], reportingOptions: [], attributeOptions: [.audioTimeRange])
    }

    /// Fetches what is needed before the first use, so a call's transcription does not wait on it.
    func prepare(_ locale: Locale) async throws {
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [try await module(locale)]) {
            try await request.downloadAndInstall()
        }
    }

    func transcribe(_ audio: URL, locale: Locale) async throws -> [Heard] {
        try await prepare(locale)
        let transcriber = try await module(locale)
        let analyzer = try await SpeechAnalyzer(inputAudioFile: try AVAudioFile(forReading: audio), modules: [transcriber], finishAfterFile: true)
        var heard: [Heard] = []
        for try await result in transcriber.results {
            heard.append(Heard(text: String(result.text.characters), start: result.range.start.seconds, end: result.range.end.seconds))
        }
        withExtendedLifetime(analyzer) {}
        return heard
    }

    /// The words of 16 kHz mono samples, which are handed over in memory.
    func words(_ samples: [Int16], locale: Locale) async throws -> String {
        try await prepare(locale)
        let transcriber = try await module(locale)
        async let said = transcriber.results.reduce(into: "") { said, result in
            said += String(result.text.characters)
        }
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let audio = try await buffer(samples, for: transcriber)
        let input = AsyncStream<AnalyzerInput> { feed in
            feed.yield(AnalyzerInput(buffer: audio))
            feed.finish()
        }
        if let last = try await analyzer.analyzeSequence(input) {
            try await analyzer.finalizeAndFinish(through: last)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        return try await said
    }

    /// The samples in the format the transcriber asks for.
    private func buffer(_ samples: [Int16], for transcriber: SpeechTranscriber) async throws -> AVAudioPCMBuffer {
        guard let given = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: false),
            let wanted = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber], considering: given),
            let heard = AVAudioPCMBuffer(pcmFormat: given, frameCapacity: AVAudioFrameCount(samples.count)),
            let converter = AVAudioConverter(from: given, to: wanted),
            let converted = AVAudioPCMBuffer(
                pcmFormat: wanted, frameCapacity: AVAudioFrameCount(Double(samples.count) * wanted.sampleRate / given.sampleRate) + 1)
        else { throw NoEnglish() }
        heard.frameLength = heard.frameCapacity
        samples.withUnsafeBufferPointer { heard.int16ChannelData?[0].update(from: $0.baseAddress!, count: $0.count) }
        // Asked for once more after it has had everything.
        nonisolated(unsafe) var left: AVAudioPCMBuffer? = heard
        var failure: NSError?
        converter.convert(to: converted, error: &failure) { _, status in
            defer { left = nil }
            status.pointee = left == nil ? .endOfStream : .haveData
            return left
        }
        if let failure { throw failure }
        return converted
    }
}

/// FluidAudio's offline diariser. Its models, at a revision the library pins, are fetched from
/// Hugging Face on first use; the audio stays here.
struct FluidDiariser: Diariser {
    func prepare() async throws {
        try await quietly { try await OfflineDiarizerManager().prepareModels() }
    }

    func turns(_ audio: URL) async throws -> [Turn] {
        let result: DiarizationResult
        do {
            result = try await quietly { try await OfflineDiarizerManager().process(audio) }
        } catch OfflineDiarizationError.noSpeechDetected {
            return []
        }
        return result.segments.map { Turn(speaker: $0.speakerId, start: TimeInterval($0.startTimeSeconds), end: TimeInterval($0.endTimeSeconds)) }
    }

    /// The library writes timing lines straight to stderr, which would bury what brain meet says.
    /// A failure is thrown, so nothing meant for the person is lost.
    private func quietly<T>(_ work: () async throws -> T) async rethrows -> T {
        let kept = dup(STDERR_FILENO)
        let null = open("/dev/null", O_WRONLY)
        dup2(null, STDERR_FILENO)
        defer {
            dup2(kept, STDERR_FILENO)
            close(kept)
            close(null)
        }
        return try await work()
    }
}
