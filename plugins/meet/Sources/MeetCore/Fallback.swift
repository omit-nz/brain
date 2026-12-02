import Foundation

/// Voice processing first. Some microphone and speaker pairs refuse it, and a plain tap still records,
/// though a call app that has voice processing on can leave it quiet.
public func withPlainFallback(_ start: (_ voiceProcessing: Bool) throws -> Void) throws {
    do {
        try start(true)
    } catch {
        FileHandle.standardError.write(Data("\nbrain meet: voice processing was refused, so the microphone may be quiet while a call app is open: \(error.localizedDescription)\n".utf8))
        try start(false)
    }
}
