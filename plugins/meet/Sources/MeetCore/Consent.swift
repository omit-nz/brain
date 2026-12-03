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

extension ConsentSource {
    /// A read, or why there was none.
    func answer() async -> Result<Reading, Error> {
        do { return .success(try await read()) } catch { return .failure(error) }
    }
}

/// One request to the consent source, whose base URL the transport holds. Only this file makes one,
/// so whoever sends it has nothing else to send.
public struct ConsentRequest: Sendable {
    public let path: String
    public let method: String
    public let headers: [String: String]
    public let body: Data?

    fileprivate init(_ method: String, _ path: String, token: String, body: Data? = nil) {
        self.method = method
        self.path = path
        var headers = ["Authorization": "Bearer \(token)"]
        if body != nil { headers["Content-Type"] = "application/json" }
        self.headers = headers
        self.body = body
    }
}

public typealias Transport = @Sendable (ConsentRequest) async throws -> (status: Int, data: Data)

/// What `work` gave within `patience`. The wait ends then whether or not the work does, and the work
/// is told to stop.
func within<T: Sendable>(_ patience: Duration, _ work: @escaping @Sendable () async throws -> T) async throws -> T {
    let (answers, send) = AsyncThrowingStream<T, Error>.makeStream()
    let working = Task {
        do { send.yield(try await work()) } catch { send.finish(throwing: error) }
    }
    let deadline = Task {
        try await Task.sleep(for: patience)
        send.finish(throwing: URLError(.timedOut))
    }
    defer {
        working.cancel()
        deadline.cancel()
    }
    var waiting = answers.makeAsyncIterator()
    guard let first = try await waiting.next() else { throw CancellationError() }
    return first
}

public enum ConsentError: Error, Equatable {
    case status(Int)
    case noToken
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
    /// For the whole of each request.
    let patience: Duration
    private let transport: Transport
    private let token: @Sendable () throws -> String

    public init(transport: @escaping Transport, patience: Duration = .seconds(4), token: @escaping @Sendable () throws -> String) {
        self.patience = patience
        self.transport = transport
        self.token = token
    }

    public func read() async throws -> Reading {
        let (status, data) = try await send(ConsentRequest("GET", "/device/live", token: try token()))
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
        _ = try? await send(ConsentRequest("POST", "/device/state", token: token, body: body))
    }

    private func send(_ request: ConsentRequest) async throws -> (status: Int, data: Data) {
        try await within(patience) { [transport] in try await transport(request) }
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

/// What a watched call has vouched for: the whole of its consent history, saved in its session. A
/// session with none was started by hand.
public struct Watched: Codable, Sendable {
    static let marginFloor: TimeInterval = 6

    public let room: String
    /// When each guest was first seen on the call, by this Mac's clock.
    public var firstSeen: [String: Date] = [:]
    public var notOk: Set<String> = []
    public var cleanUntil: Date
    public var margin = Watched.marginFloor
    /// Nothing was heard on either side from the start.
    public var silent = false
    /// The call's note goes where nothing reads it.
    public var hold = false
    public var stop: Stop?

    /// How far the audio may be kept.
    public var keepUntil: Date {
        silent ? .distantPast : notOk.compactMap { firstSeen[$0] }.reduce(cleanUntil, min) - margin
    }

    mutating func fold(_ read: Reading, sent: Date) {
        // The source's clock places the presence; this Mac's clock dates it.
        let presence = min(sent, sent - read.asOf.timeIntervalSince(read.presenceAt))
        for seat in read.guests {
            if seat.here && firstSeen[seat.pid] == nil { firstSeen[seat.pid] = presence }
            if !seat.ok { notOk.insert(seat.pid) }
        }
        if read.room == room && read.hold { hold = true }
        margin = max(Watched.marginFloor, Double(read.marginMs) / 1000)
    }

    /// A read made after the call can only take from what it vouched for.
    mutating func withdraw(_ read: Reading) {
        let before = keepUntil
        notOk.formUnion(read.guests.filter { !$0.ok }.map(\.pid))
        if read.room == room && read.hold { hold = true }
        if keepUntil < before { stop = stop ?? .guestDeclined }
    }
}

/// Decides from the history of polls what of a call may be kept.
public struct Tracker: Sendable {
    /// The most that may pass between two usable reads of a call: a poll, its timeout and slack.
    public static let gapLimit: TimeInterval = 8
    private static let skew = 10_000.0
    private static let stoppedFor: TimeInterval = 12 * 3600
    private static let file = "watch-state.json"
    /// In place of a room's name: which rooms were stopped is not known.
    private static let anyRoom = "*"

    private struct Live: Sendable {
        var sent: Date
        var gone = 0
    }

    /// What the call being recorded, or the one that just ended, has vouched for.
    public private(set) var watched: Watched?
    /// How the polls of the call being recorded stand; nil when none is.
    private var live: Live?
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

    /// The read, when it is one to decide anything from.
    static func usable(_ read: Result<Reading, Error>, now: Date) -> Reading? {
        guard case .success(let read) = read,
            abs(milliseconds(read.asOf.timeIntervalSince(now))) <= skew,
            (0...skew).contains(milliseconds(read.asOf.timeIntervalSince(read.presenceAt))),
            // A clean answer names one room and gives no reason against it.
            !read.clean || (read.room != nil && read.why == nil)
        else { return nil }
        return read
    }

    /// Takes who a read of the call says is on it, ahead of deciding anything from it.
    mutating func heed(_ read: Reading, sent: Date) {
        if live != nil && read.room == watched?.room { watched?.fold(read, sent: sent) }
    }

    /// The call just started was never recorded: its room may start again.
    mutating func forget() {
        live = nil
    }

    /// Ends a room's call from outside the polls, so it never starts again.
    mutating func stop(_ room: String, at: Date) {
        stopped[room] = at
        live = nil
    }

    /// One poll: `sent` is when it was asked, `now` when this Mac took it, `hearing` false once a
    /// recording has been silent on both sides since it started.
    public mutating func step(
        read: Result<Reading, Error>, sent: Date, now: Date, hearing: Bool, people: Verdict
    ) -> Step {
        stopped = stopped.filter { now.timeIntervalSince($0.value) < Self.stoppedFor }
        let usable = Self.usable(read, now: now)
        guard var watched, var live else { return begin(usable, sent: sent, now: now, people: people) }
        let step = follow(&watched, &live, usable, sent: sent, hearing: hearing, people: people)
        self.live = live
        if case .end(_, let stop) = step {
            watched.stop = stop
            stopped[watched.room] = now
            self.live = nil
        }
        self.watched = watched
        return step
    }

    private func follow(
        _ watched: inout Watched, _ live: inout Live, _ read: Reading?, sent: Date, hearing: Bool, people: Verdict
    ) -> Step {
        // Before anything can end the call, since every end says how far it keeps.
        if !hearing { watched.silent = true }
        func end(_ stop: Stop?) -> Step { .end(keepUntil: watched.keepUntil, stop: stop) }
        // A clean answer about another room says nothing about this one.
        guard let read, !read.clean || read.room == watched.room else { return end(.unreachable) }
        // Every usable read says who is here and who is not ok, whatever else it decides.
        watched.fold(read, sent: sent)
        // A read sent before the last one means the clock was set back, which hides how long it was.
        guard (0...milliseconds(Self.gapLimit)).contains(milliseconds(sent.timeIntervalSince(live.sent))) else {
            return end(.unreachable)
        }
        live.sent = sent
        if read.clean {
            switch people {
            case .deny: return end(.guestDeclined)
            case .failed: return end(.unreachable)
            case .allow: break
            }
            watched.cleanUntil = sent
            live.gone = 0
        } else if read.why == .noneLive {
            live.gone += 1
            // One empty read is a reconnect; two are a call that is over.
            if live.gone >= 2 { return end(nil) }
        } else {
            return end(Stop(read.why))
        }
        return watched.silent ? end(.noSound) : .keep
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
        var watched = Watched(room: room, cleanUntil: sent)
        watched.fold(read, sent: sent)
        self.watched = watched
        live = Live(sent: sent)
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
