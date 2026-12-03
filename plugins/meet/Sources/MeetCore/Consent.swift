import Foundation

/// A guest of the live room, as the consent source lists them.
public struct Seat: Decodable, Sendable {
    public let pid: String
    public let ok: Bool
    public let here: Bool
    /// The name the guest typed, on a row that is here. Held in memory for the people calls only:
    /// never printed, posted, saved or given to a transcriber.
    public let label: String?
}

public enum Why: String, Decodable, Sendable {
    case guestDeclined = "guest_declined"
    case unknown, multiple
    case noneLive = "none_live"
}

/// One answer of the consent source.
public struct Reading: Decodable, Sendable {
    public let asOf: Date
    public let presenceAt: Date
    public let marginMs: Int
    public let room: String?
    /// The room's note is to be held where nothing reads it.
    public let hold: Bool
    public let clean: Bool
    public let why: Why?
    public let guests: [Seat]
}

/// How a watched call ended, when it did not end by the host leaving.
public enum Stop: String, Codable, Sendable {
    case guestDeclined, unknown, multiple, unreachable, noSound
}

public enum State: String, Sendable {
    case idle, recording, stopped
}

public enum Reason: String, Sendable {
    case guest_declined, unknown, unreachable, no_sound, ended

    public init(_ stop: Stop?) {
        switch stop {
        case nil: self = .ended
        case .guestDeclined: self = .guest_declined
        case .unknown, .multiple: self = .unknown
        case .unreachable: self = .unreachable
        case .noSound: self = .no_sound
        }
    }
}

public enum Kept: String, Sendable {
    case all, part, none

    public init(keepUntil: Date, started: Date, stop: Stop?) {
        if keepUntil <= started { self = .none } else { self = stop == nil ? .all : .part }
    }
}

/// What `brain people` adds to a clean read. It only ever takes away.
public enum Verdict: Sendable {
    case allow, deny, failed
}

public protocol ConsentSource: Sendable {
    func read() async throws -> Reading
    func post(room: String?, state: State, reason: Reason?, kept: Kept?) async
}

/// One request to the consent source, whose base URL the transport holds.
public typealias Transport = @Sendable (_ path: String, _ method: String, _ headers: [String: String], _ body: Data?) async throws -> (status: Int, data: Data)

public enum ConsentError: Error, Equatable {
    case status(Int)
}

private struct Post: Encodable {
    let room: String?
    let state: String
    let reason: String?
    let kept: String?

    enum Key: String, CodingKey { case room, state, reason, kept }

    func encode(to encoder: Encoder) throws {
        var fields = encoder.container(keyedBy: Key.self)
        // `room` is always sent, as null when there is none; the other two only with a stop.
        try fields.encode(room, forKey: .room)
        try fields.encode(state, forKey: .state)
        try fields.encodeIfPresent(reason, forKey: .reason)
        try fields.encodeIfPresent(kept, forKey: .kept)
    }
}

/// The two requests brain makes of a consent source.
public final class ConsentClient: ConsentSource {
    private let transport: Transport
    private let token: @Sendable () throws -> String

    public init(transport: @escaping Transport, token: @escaping @Sendable () throws -> String) {
        self.transport = transport
        self.token = token
    }

    public func read() async throws -> Reading {
        let (status, data) = try await transport("/device/live", "GET", ["Authorization": "Bearer \(try token())"], nil)
        guard status == 200 else { throw ConsentError.status(status) }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .millisecondsSince1970
        return try decoder.decode(Reading.self, from: data)
    }

    /// A post only feeds the host's card: one that fails is not retried and changes nothing here.
    public func post(room: String?, state: State, reason: Reason?, kept: Kept?) async {
        guard let token = try? token(),
            let body = try? JSONEncoder().encode(Post(room: room, state: state.rawValue, reason: reason?.rawValue, kept: kept?.rawValue))
        else { return }
        _ = try? await transport("/device/state", "POST", ["Authorization": "Bearer \(token)", "Content-Type": "application/json"], body)
    }
}

public enum Step: Equatable, Sendable {
    case idle
    /// A call that was never started, and why.
    case refuse(room: String?, stop: Stop)
    case start(room: String)
    case keep
    case end(keepUntil: Date, stop: Stop?)
}

/// Whole milliseconds, which is what the wire carries. A `Double`, since a time the source made up
/// may fit no integer.
private func milliseconds(_ interval: TimeInterval) -> Double {
    (interval * 1000).rounded()
}

/// Decides from the history of polls what of a call may be kept.
public struct Tracker: Sendable {
    /// The most that may pass between two usable reads of a call: a poll, its timeout and slack.
    public static let gapLimit: TimeInterval = 8
    private static let marginFloor: TimeInterval = 6
    private static let skew = 10_000.0
    private static let stoppedFor: TimeInterval = 12 * 3600
    private static let file = "watch-state.json"
    /// In place of a room's name: which rooms were stopped is not known.
    private static let anyRoom = "*"

    /// The call being recorded, or the one that just ended.
    public struct Call: Sendable {
        public let room: String
        public let started: Date
        public var firstSeen: [String: Date] = [:]
        public var notOk: Set<String> = []
        public var cleanUntil: Date
        public var margin: TimeInterval
        public var hold = false
        public var stop: Stop?
        public var over = false
        var lastSent: Date
        var gone = 0
        /// Nothing was heard on either side from the start, so there is nothing to keep.
        var silent = false

        public var keepUntil: Date {
            silent ? started : notOk.compactMap { firstSeen[$0] }.reduce(cleanUntil, min) - margin
        }

        mutating func fold(_ read: Reading, sent: Date) {
            // The source's clock places the presence; this Mac's clock dates it.
            let presence = min(sent, sent - read.asOf.timeIntervalSince(read.presenceAt))
            for seat in read.guests {
                if seat.here && firstSeen[seat.pid] == nil { firstSeen[seat.pid] = presence }
                if !seat.ok { notOk.insert(seat.pid) }
            }
            if read.room == room && read.hold { hold = true }
            margin = max(Tracker.marginFloor, Double(read.marginMs) / 1000)
        }
    }

    public private(set) var call: Call?
    /// Rooms whose call was ended, and when, so the same call never starts again.
    private var stopped: [String: Date] = [:]

    public init() {}

    /// With the stopped rooms an earlier run left in `work`.
    public init(_ work: URL) {
        let url = work.appendingPathComponent(Self.file)
        guard FileManager.default.fileExists(atPath: url.path) else { return }
        do {
            stopped = try JSONDecoder().decode([String: Date].self, from: Data(contentsOf: url))
        } catch {
            // Any room may be one that was stopped, until nobody is on a call.
            stopped = [Self.anyRoom: .distantFuture]
        }
    }

    public func save(_ work: URL) throws {
        let url = work.appendingPathComponent(Self.file)
        try JSONEncoder().encode(stopped).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    /// Puts what the call may keep into its session.
    public func save(into session: inout Session) {
        guard let call else { return }
        session.watch = true
        session.room = call.room
        session.firstSeen = call.firstSeen
        session.notOk = call.notOk.sorted()
        session.cleanUntil = call.cleanUntil
        session.keepUntil = call.keepUntil
        session.marginSeconds = call.margin
        session.hold = call.hold
        session.stop = call.stop
    }

    private static func usable(_ read: Result<Reading, Error>, now: Date) -> Reading? {
        guard case .success(let read) = read,
            abs(milliseconds(read.asOf.timeIntervalSince(now))) <= skew,
            (0...skew).contains(milliseconds(read.asOf.timeIntervalSince(read.presenceAt))),
            // A clean answer names one room and gives no reason against it.
            !read.clean || (read.room != nil && read.why == nil)
        else { return nil }
        return read
    }

    /// One poll: `sent` is when it was asked, `now` when this Mac took it, `hearing` false once a
    /// recording has been silent on both sides since it started.
    public mutating func step(
        read: Result<Reading, Error>, sent: Date, now: Date, hearing: Bool, people: Verdict
    ) -> Step {
        stopped = stopped.filter { now.timeIntervalSince($0.value) < Self.stoppedFor }
        let usable = Self.usable(read, now: now)
        if var call, !call.over {
            let step = follow(&call, usable, sent: sent, hearing: hearing, people: people)
            if case .end(_, let stop) = step {
                call.over = true
                call.stop = stop
                stopped[call.room] = now
            }
            self.call = call
            return step
        }
        return begin(usable, sent: sent, now: now, people: people)
    }

    private func follow(_ call: inout Call, _ read: Reading?, sent: Date, hearing: Bool, people: Verdict) -> Step {
        // Before anything can end the call, since every end says how far it keeps.
        if !hearing { call.silent = true }
        func end(_ stop: Stop?) -> Step { .end(keepUntil: call.keepUntil, stop: stop) }
        // A clean answer about another room says nothing about this one.
        guard let read, !read.clean || read.room == call.room else { return end(.unreachable) }
        // Every usable read says who is here and who is not ok, whatever else it decides.
        call.fold(read, sent: sent)
        guard milliseconds(sent.timeIntervalSince(call.lastSent)) <= milliseconds(Self.gapLimit) else { return end(.unreachable) }
        call.lastSent = sent
        if read.clean {
            switch people {
            case .deny: return end(.guestDeclined)
            case .failed: return end(.unreachable)
            case .allow: break
            }
            call.cleanUntil = sent
            call.gone = 0
        } else if read.why == .noneLive {
            call.gone += 1
            // One empty read is a reconnect; two are a call that is over.
            if call.gone >= 2 { return end(nil) }
        } else {
            return end(Stop(read.why))
        }
        return call.silent ? end(.noSound) : .keep
    }

    private mutating func begin(_ read: Reading?, sent: Date, now: Date, people: Verdict) -> Step {
        guard let read else { return .idle }
        if read.why == .noneLive {
            stopped = [:]
            return .idle
        }
        if stopped[Self.anyRoom] != nil { return .idle }
        if let room = read.room, stopped[room] != nil { return .idle }
        if !read.clean { return .refuse(room: read.room, stop: Stop(read.why)) }
        guard let room = read.room, people != .failed else { return .idle }
        if people == .deny { return .refuse(room: room, stop: .guestDeclined) }
        var call = Call(room: room, started: now, cleanUntil: sent, margin: Self.marginFloor, lastSent: sent)
        call.fold(read, sent: sent)
        self.call = call
        return .start(room: room)
    }
}

extension Stop {
    /// A read that is not clean and gives no reason counts as unknown.
    init(_ why: Why?) {
        switch why {
        case .guestDeclined: self = .guestDeclined
        case .multiple: self = .multiple
        case .unknown, .noneLive, nil: self = .unknown
        }
    }
}
