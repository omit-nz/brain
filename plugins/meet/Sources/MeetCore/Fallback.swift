/// Voice processing first. Some microphone and speaker pairs refuse it, and a plain tap still records.
public func withPlainFallback<T>(_ start: (_ voiceProcessing: Bool) throws -> T) throws -> T {
    do { return try start(true) } catch { return try start(false) }
}
