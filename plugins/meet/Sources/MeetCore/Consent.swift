import Foundation

/// A guest of the live room, as the consent source lists them.
public struct Seat: Decodable, Sendable {
    /// meet's own id for the guest.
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
public enum Verdict: Equatable, Sendable {
    case allow
    /// The guests it knows to have said no, who count as the source's own no does.
    case deny([String])
    case failed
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
    /// A body naming a room or a guest by anything but meet's own id.
    case foreignID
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
    /// The seconds the contract gives the whole of a request.
    public static let limit: TimeInterval = 4
    /// For the whole of each request.
    let patience: Duration
    private let transport: Transport
    private let token: @Sendable () throws -> String

    public init(transport: @escaping Transport, patience: Duration = .seconds(ConsentClient.limit), token: @escaping @Sendable () throws -> String) {
        self.patience = patience
        self.transport = transport
        self.token = token
    }

    public func read() async throws -> Reading {
        let (status, data) = try await send(ConsentRequest("GET", "/device/live", token: try token()))
        guard status == 200 else { throw ConsentError.status(status) }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .millisecondsSince1970
        let read = try decoder.decode(Reading.self, from: data)
        guard read.namesOnlyMeetIds else { throw ConsentError.foreignID }
        return read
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

extension Reading {
    /// Whether the room and every guest go by meet's own ids: 20 of a to z and 2 to 7, and 32 hex
    /// digits. Both are saved with a call and sent back, so no guest's own words may pass for one.
    fileprivate var namesOnlyMeetIds: Bool {
        func made(_ id: String, of length: Int, _ allowed: (Character) -> Bool) -> Bool {
            id.utf8.count == length && id.allSatisfy { $0.isASCII && allowed($0) }
        }
        return room.map { made($0, of: 20) { $0.isLowercase || "234567".contains($0) } } ?? true
            && guests.allSatisfy { made($0.pid, of: 32, \.isHexDigit) }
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

extension Reading {
    /// When the presence it speaks of was, by this Mac's clock: the source's clock gives its age.
    fileprivate func presence(sent: Date) -> Date {
        min(sent, sent - asOf.timeIntervalSince(presenceAt))
    }
}

/// What the consent source has vouched for of a call: the whole of its history, saved in its
/// session, which it limits. A session with none is limited by nothing.
public struct Watched: Codable, Sendable {
    static let marginFloor: TimeInterval = 6

    /// The meet call, or nil for a call recorded by hand, which no meet call is.
    public let room: String?
    /// When each guest was first seen on the call, by this Mac's clock.
    public var firstSeen: [String: Date] = [:]
    public var notOk: Set<String> = []
    public var cleanUntil: Date
    public var margin = Watched.marginFloor
    /// Nothing was heard on either side from the start.
    public var silent = false
    /// The call's note goes where nothing reads it.
    public var hold = false
    /// Why the call was ended; nil when the host left or nothing has ended it. `stop` puts a no that
    /// has fixed the cut ahead of it.
    var halted: Stop?

    /// How the call ended, when not by the host leaving. A no that reaches back past the last clean
    /// read has fixed the cut, so it is the reason whatever else ended the call.
    public var stop: Stop? {
        notOk.contains { (firstSeen[$0] ?? .distantFuture) < cleanUntil } ? .guestDeclined : halted
    }

    /// How far the audio may be kept.
    public var keepUntil: Date {
        silent ? .distantPast : notOk.compactMap { firstSeen[$0] }.reduce(cleanUntil, min) - margin
    }

    /// Takes what a read says of who is on a call and of what may be kept of this one.
    mutating func fold(_ read: Reading, sent: Date) {
        let presence = read.presence(sent: sent)
        for seat in read.guests {
            if seat.here && firstSeen[seat.pid] == nil { firstSeen[seat.pid] = presence }
            if !seat.ok { notOk.insert(seat.pid) }
        }
        if read.hold { hold = true }
        margin = max(margin, Double(read.marginMs) / 1000)
    }

    /// Takes the next answer for a call being recorded, asked after the one at `last`, and says
    /// whether the call goes on. A read vouches for a meet call when every guest on it has agreed,
    /// and for one recorded by hand when nobody is on a meet call; what was vouched for stays so.
    /// `over` once nobody has been on a call for two reads, `hearing` false once the recording has
    /// been silent on both sides since it started.
    mutating func follow(_ read: Reading?, sent: Date, after last: Date, over: Bool, hearing: Bool, people: Verdict) -> Step {
        // Before anything can end the call, since every end says how far it keeps.
        if !hearing { silent = true }
        func end(_ why: Stop?) -> Step {
            halted = why
            return .end(keepUntil: keepUntil, stop: stop)
        }
        // An answer about another room says nothing about this one. A call recorded by hand has no
        // room: a read naming any is one that does not vouch for it.
        guard let read, room == nil || read.room == nil || read.room == room else { return end(.unreachable) }
        // Every such read says who is here and who is not ok, whatever else it decides.
        fold(read, sent: sent)
        if case .deny(let pids) = people { notOk.formUnion(pids) }
        // Decision row 3: nothing is carried across a gap in the answers.
        guard milliseconds(sent.timeIntervalSince(last)) <= milliseconds(Tracker.gapLimit) else { return end(.unreachable) }
        if room == nil ? read.why == .noneLive : read.clean {
            switch people {
            case .deny: return end(.guestDeclined)
            case .failed: return end(.unreachable)
            case .allow: break
            }
            // Vouched for only as of the presence the read speaks of.
            cleanUntil = max(cleanUntil, read.presence(sent: sent))
        } else if read.why == .noneLive {
            if over { return end(nil) }
        } else {
            return end(Stop(read.why))
        }
        if silent { return end(.noSound) }
        // A no that has fixed the cut leaves nothing further to record.
        return stop == nil ? .keep : end(.guestDeclined)
    }

    /// A read made after the call, folded as any other: it moves no clean read, so it can only take
    /// from what was vouched for. One about another room says nothing of it, and none is about a
    /// call recorded by hand once that is over.
    mutating func withdraw(_ read: Reading, sent: Date) {
        if let room, read.room == room { fold(read, sent: sent) }
    }
}

/// Decides from the history of polls what of a call may be kept.
public struct Tracker: Sendable {
    /// How often the source is asked.
    public static let poll: TimeInterval = 2
    /// The most that may pass between two usable reads of a call: a poll, its timeout and slack.
    public static let gapLimit: TimeInterval = poll + ConsentClient.limit + 2
    private static let skew = 10_000.0
    private static let stoppedFor: TimeInterval = 12 * 3600
    private static let file = "watch-state.json"
    /// In place of a room's name: which rooms were stopped is not known.
    private static let anyRoom = "*"

    /// What the call being recorded, or the one that just ended, has vouched for.
    public private(set) var watched: Watched?
    /// What row 3 counts the next answer's gap from: when the call began to be recorded, then when
    /// the last answer was asked for. Nil when none is being recorded.
    private var lastSent: Date?
    /// Usable `none_live` reads in a row.
    private var gone = 0
    /// Rooms whose call was ended, and when, so the same call never starts again.
    private var stopped: [String: Date] = [:]
    /// The stopped rooms as `work` last took them.
    private var saved: [String: Date] = [:]

    public init() {}

    /// With the stopped rooms an earlier run left in `work`.
    public init(_ work: URL) {
        let url = work.appendingPathComponent(Self.file)
        guard FileManager.default.fileExists(atPath: url.path) else { return }
        do {
            stopped = try JSONDecoder().decode([String: Date].self, from: Data(contentsOf: url))
            saved = stopped
        } catch {
            // Any room may be one that was stopped, until nobody is on a call.
            stopped = [Self.anyRoom: .distantFuture]
        }
    }

    public mutating func save(_ work: URL) throws {
        guard stopped != saved else { return }
        let url = work.appendingPathComponent(Self.file)
        try JSONEncoder().encode(stopped).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        saved = stopped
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

    /// Nobody has been on a call for two reads in a row: one alone is a reconnect. Recording or not,
    /// this is what ends a call and lets a stopped room start again.
    var over: Bool { gone >= 2 }

    /// Takes who a read of the call says is on it, ahead of deciding anything from it.
    mutating func heed(_ read: Reading, sent: Date) {
        if lastSent != nil && read.room == watched?.room { watched?.fold(read, sent: sent) }
    }

    /// The call the last step started is now being recorded; until this is said, the next step
    /// starts it afresh. Row 3 counts its first gap from `origin`: when capture had started, less any
    /// time the Mac slept while it was starting.
    mutating func recording(since origin: Date) {
        lastSent = origin
    }

    /// Whether `room`'s call may not start again.
    func isStopped(_ room: String?) -> Bool {
        stopped[Self.anyRoom] != nil || room.flatMap { stopped[$0] } != nil
    }

    /// Ends a room's call from outside the polls, so it never starts again.
    mutating func stop(_ room: String, at: Date) {
        keep(room, stoppedAt: at)
        lastSent = nil
    }

    /// A stop never lapses sooner for an older one.
    private mutating func keep(_ room: String, stoppedAt at: Date) {
        stopped[room] = max(at, stopped[room] ?? at)
    }

    /// Whether a call a watch left, vouched for up to `vouched`, is too old for its room's name to
    /// still mean it.
    static func isPast(_ vouched: Date, now: Date) -> Bool {
        now.timeIntervalSince(vouched) >= stoppedFor
    }

    /// A no has taken from what a call of `room` that a watch left had vouched for: one of its room
    /// being recorded ends at this poll, and none starts, for as long as the name still means it.
    mutating func declined(_ room: String, vouched: Date, now: Date) {
        if lastSent != nil && watched?.room == room && !Self.isPast(vouched, now: now) {
            watched?.halted = .guestDeclined
        } else {
            keep(room, stoppedAt: vouched)
        }
    }

    /// A call a watch left stopped stays stopped, even when the kill came before that was noted. The
    /// stop is dated by the call, so it lapses as any other.
    mutating func stopLeft(in work: URL) {
        for folder in unfinished(in: work) {
            guard let watched = (try? Session.read(folder))?.watched, let room = watched.room, watched.stop != nil else { continue }
            stop(room, at: watched.cleanUntil)
        }
    }

    /// One poll: `sent` is when it was asked, `now` when this Mac took it, `hearing` false once a
    /// recording has been silent on both sides since it started.
    public mutating func step(
        read: Result<Reading, Error>, sent: Date, now: Date, hearing: Bool, people: Verdict
    ) -> Step {
        stopped = stopped.filter { now.timeIntervalSince($0.value) < Self.stoppedFor }
        let usable = Self.usable(read, now: now)
        gone = usable?.why == .noneLive ? gone + 1 : 0
        defer { if over { stopped = [:] } }
        guard var watched, let last = lastSent else { return begin(usable, sent: sent, people: people) }
        let step = watched.follow(usable, sent: sent, after: last, over: over, hearing: hearing, people: people)
        lastSent = sent
        if case .end = step, let room = watched.room { stop(room, at: now) }
        self.watched = watched
        return step
    }

    private mutating func begin(_ read: Reading?, sent: Date, people: Verdict) -> Step {
        guard let read, read.why != .noneLive else { return .idle }
        if isStopped(read.room) { return .idle }
        if !read.clean { return .refuse(room: read.room, stop: Stop(read.why)) }
        guard let room = read.room, people != .failed else { return .idle }
        if people != .allow { return .refuse(room: room, stop: .guestDeclined) }
        var watched = Watched(room: room, cleanUntil: read.presence(sent: sent))
        watched.fold(read, sent: sent)
        self.watched = watched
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
