import Foundation

/// Whether buffers arrive as fast as the sound they claim to hold. Most of the last five seconds has
/// to be off, so a late buffer or the gap of a device change says nothing.
struct RateWatch {
    private static let window: TimeInterval = 5
    private var last: (at: TimeInterval, seconds: TimeInterval?)?
    private var since: TimeInterval = 0
    private var seen: [(at: TimeInterval, off: Bool)] = []
    private var wrong = false

    /// Forgets everything, and gives the verdict to take back if one stands.
    mutating func restart() -> Bool? {
        defer { self = RateWatch() }
        return wrong ? false : nil
    }

    /// `seconds` is the sound the buffer claims to hold, nil for one that could not be used. Gives
    /// the new verdict when it changes.
    mutating func note(at: TimeInterval, seconds: TimeInterval?) -> Bool? {
        defer { last = (at, seconds) }
        // Nothing arrived for a while: the device changed, or nothing was playing. Start over.
        guard let last, at - last.at < 1 else {
            since = at
            seen = []
            return nil
        }
        if seconds == nil {
            seen.append((at, true))
        } else if let claimed = last.seconds {
            seen.append((at, abs(at - last.at - claimed) > claimed * 0.2))
        }
        seen.removeAll { $0.at <= at - Self.window }
        guard at - since >= Self.window, !seen.isEmpty else { return nil }
        let now = seen.count(where: \.off) * 2 > seen.count
        guard now != wrong else { return nil }
        wrong = now
        return now
    }
}
