import Foundation

/// What brain-meet was asked to do.
public enum Mode: Equatable {
    case record, check, retry, drop
    /// 16 kHz mono samples on stdin, their words on stdout: no call, no question and no file. The
    /// language is `en_NZ` unless one is given: `transcribe en_AU`.
    case transcribe(locale: String)

    public init?(arguments: [String]) {
        switch arguments {
        case []: self = .record
        case ["check"]: self = .check
        case ["retry"]: self = .retry
        case ["drop"]: self = .drop
        case ["transcribe"]: self = .transcribe(locale: defaultLocale)
        case let a where a.count == 2 && a[0] == "transcribe" && isLocale(a[1]): self = .transcribe(locale: a[1])
        default: return nil
        }
    }
}

/// What a voice note is heard in when none is asked for.
public let defaultLocale = "en_NZ"

/// Whether `id` is a language and a region as Apple writes them, `en_AU`, or a language alone.
func isLocale(_ id: String) -> Bool {
    id.wholeMatch(of: /[a-z]{2,3}(_[A-Z]{2})?/) != nil
}

/// The signed 16-bit little-endian samples `pcm` holds, or nil when it holds half of one.
public func samples(_ pcm: Data) -> [Int16]? {
    guard pcm.count.isMultiple(of: 2) else { return nil }
    return stride(from: pcm.startIndex, to: pcm.endIndex, by: 2).map { at in
        Int16(bitPattern: UInt16(pcm[at]) | UInt16(pcm[at + 1]) << 8)
    }
}

/// What `transcribe` leaves on stdout, and its exit code: brain takes the one only with a 0.
public struct Transcribed: Equatable, Sendable {
    public let said: String
    public let code: Int32

    public init(said: String, code: Int32) {
        self.said = said
        self.code = code
    }
}

public func transcribe(_ pcm: Data, hear: ([Int16]) async throws -> String) async -> Transcribed {
    let failed = Transcribed(said: "", code: 1)
    guard let samples = samples(pcm) else { return failed }
    // The transcriber never returns from audio with no frames.
    if samples.isEmpty { return Transcribed(said: "", code: 0) }
    do {
        return Transcribed(said: try await hear(samples), code: 0)
    } catch {
        return failed
    }
}

/// Calls `end` once `time` is up, from a queue that an engine which hangs does not hold up.
public func deadline(_ time: DispatchTimeInterval, end: @escaping @Sendable () -> Void) {
    DispatchQueue.global().asyncAfter(deadline: .now() + time, execute: end)
}
