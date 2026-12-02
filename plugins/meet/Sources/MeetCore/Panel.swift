import Foundation

public enum PanelState: Equatable, Sendable {
    case waiting, playing, notHeard, soundOff, couldNotCheck, heard, alreadyOn
}

/// What the permissions panel shows for one permission, and when it may test again. No window and no
/// sound here: the panel in `brain-meet` draws this and runs the test.
public struct Panel: Sendable {
    public private(set) var state: PanelState
    private let permission: Permission
    private var lastBegan: Date?

    public init(permission: Permission, alreadyGranted: Bool) {
        self.permission = permission
        state = alreadyGranted ? .alreadyOn : .waiting
    }

    /// A test makes a sound, so one runs at most every five seconds and never over another.
    public mutating func begin(at now: Date) -> Bool {
        guard canCheck, lastBegan.map({ now.timeIntervalSince($0) >= 5 }) ?? true else { return false }
        lastBegan = now
        state = .playing
        return true
    }

    public mutating func finish(_ verdict: Verdict) {
        switch verdict {
        case .granted: state = .heard
        case .notHeard: state = .notHeard
        case .soundOff: state = .soundOff
        case .couldNotTest: state = .couldNotCheck
        }
    }

    public var canCheck: Bool { state != .playing }

    /// Only a panel opened on a permission that already works goes away without being asked to.
    public var closesItself: Bool { state == .alreadyOn }

    public var steps: [String] { permission.steps }

    public var status: String {
        switch state {
        case .waiting: "Listening for a test tone"
        case .playing: "Playing a short tone"
        case .notHeard: "No tone yet. Check brain is switched on and your sound is up."
        case .soundOff: "Your sound is off. Turn it up and brain will check again."
        case .couldNotCheck: "brain could not run the check. Check again in a moment."
        case .heard: ""
        case .alreadyOn: "Nothing to do. brain can already hear your calls."
        }
    }
}
