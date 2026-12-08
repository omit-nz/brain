import Foundation

/// Voice processing first. Some microphone and speaker pairs refuse it, and a plain tap still records,
/// though a call app that has voice processing on can leave it quiet. Returns the refusal only once
/// the plain tap has started: a device that is gone fails both, and that is no refusal to report.
@discardableResult
public func withPlainFallback(_ start: (_ voiceProcessing: Bool) throws -> Void) throws -> Error? {
    do {
        try start(true)
        return nil
    } catch {
        try start(false)
        return error
    }
}
