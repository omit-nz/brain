import Foundation

/// Voice processing first. Some microphone and speaker pairs refuse it, and a plain tap still records,
/// though a call app that has voice processing on can leave it quiet. The refusal is reported only once
/// the plain tap has started: a device that is gone fails both, and that is no refusal to report.
public func withPlainFallback(refused: (Error) -> Void, _ start: (_ voiceProcessing: Bool) throws -> Void) throws {
    do {
        try start(true)
    } catch {
        try start(false)
        refused(error)
    }
}
