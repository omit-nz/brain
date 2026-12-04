import Foundation

public enum PanelState: Equatable, Sendable {
    case waiting, playing, notHeard, soundOff, couldNotCheck, heard, alreadyOn
}

/// What the permissions panel shows for one permission, and when it may test again. No window and no
/// sound here: the panel in `brain-meet` draws this and runs the test.
public struct Panel: Sendable {
    public private(set) var state: PanelState
    private let permission: Permission
    private let holder: String
    private var lastBegan: Date?

    /// `holder` is the app the person drags in: brain's own app, or the terminal brain runs in.
    public init(permission: Permission, alreadyGranted: Bool, holder: String) {
        self.permission = permission
        self.holder = holder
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

    public var steps: [String] { permission.steps(holder: holder) }

    public var status: String {
        switch state {
        case .waiting: permission == .microphone ? "Waiting for you to switch it on" : "Listening for a test tone"
        case .playing: permission == .microphone ? "Checking the microphone" : "Playing a short tone"
        case .notHeard:
            permission == .microphone
                ? "Not on yet. Check Microphone is switched on for \(holder)."
                : "No tone yet. Check \(holder) is switched on and your sound is up."
        case .soundOff: "Your sound is off. Turn it up and the check will run again."
        case .couldNotCheck: "The check could not run. Check again in a moment."
        case .heard: ""
        case .alreadyOn: "Nothing to do. \(holder) can already hear your calls."
        }
    }
}
