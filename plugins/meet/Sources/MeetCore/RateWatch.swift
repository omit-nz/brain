import Foundation

/// Whether buffers arrive as fast as the sound they claim to hold. Most of the last five seconds of
/// arrival has to be off, so a late buffer says nothing. A gap says nothing either way: a call may
/// send sound only while someone speaks.
struct RateWatch {
    private static let window: TimeInterval = 5
    private var last: (at: TimeInterval, seconds: TimeInterval?)?
    private var seen: [(took: TimeInterval, off: Bool)] = []
    private var counted: TimeInterval = 0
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
        guard let last, at - last.at < 1 else { return nil }
        let took = at - last.at
        if seconds == nil {
            seen.append((took, true))
        } else if let claimed = last.seconds {
            seen.append((took, abs(took - claimed) > claimed * 0.2))
        } else {
            return nil
        }
        counted += seen[seen.count - 1].took
        while counted - seen[0].took >= Self.window { counted -= seen.removeFirst().took }
        guard counted >= Self.window else { return nil }
        let now = seen.count(where: \.off) * 2 > seen.count
        guard now != wrong else { return nil }
        wrong = now
        return now
    }
}
