import Foundation

/// What brain itself knows of the people on a call. It can only take a recording away.
public protocol People: Sendable {
    /// Asked about the guests of a clean read.
    func mayRecord(_ guests: [Seat]) async -> Verdict
    /// Tells brain a guest asked not to be recorded. False when it could not be told.
    func noteDecline(room: String, name: String) async -> Bool
}

/// A program that was started.
public protocol Spawned: Sendable {
    /// Its exit status and what it wrote to stdout, once it has ended.
    func result() async -> (status: Int32, output: Data)
    func terminate()
}

/// Starts a program with `input` on its stdin.
public typealias Spawn = @Sendable (_ executable: URL, _ arguments: [String], _ input: Data) throws -> Spawned

private struct Who: Encodable {
    var pid: String?
    let names: [String]
}

private struct Ask: Encodable {
    var scope = "record"
    var source: String?
    var evidence: String?
    let who: [Who]
}

private struct Answer: Decodable {
    let verdict: String
    let pids: [String]?
}

/// `brain people`, asked on stdin and answered on stdout. Anything but a clear answer in time is no
/// answer.
public struct BrainPeople: People {
    private static let patience = Duration.seconds(1)
    private let brain: String?
    private let spawn: Spawn

    public init(brain: String?, spawn: @escaping Spawn) {
        self.brain = brain
        self.spawn = spawn
    }

    /// Nil when brain says it has no people commands: then nothing is started.
    public init?(_ env: Env, spawn: @escaping Spawn) {
        guard env.people else { return nil }
        self.init(brain: env.brain, spawn: spawn)
    }

    public func mayRecord(_ guests: [Seat]) async -> Verdict {
        let who = guests.filter(\.here).compactMap { seat in seat.label.map { Who(pid: seat.pid, names: [$0]) } }
        if who.isEmpty { return .allow }
        guard let (status, output) = await run("may-record", Ask(who: who)),
            let answer = try? JSONDecoder().decode(Answer.self, from: output)
        else { return .failed }
        switch (status, answer.verdict) {
        case (0, "allow"): return .allow
        case (1, "deny") where answer.pids != nil: return .deny
        default: return .failed
        }
    }

    public func noteDecline(room: String, name: String) async -> Bool {
        await run("note-decline", Ask(source: "meet", evidence: room, who: [Who(names: [name])]))?.status == 0
    }

    /// Nil when the program could not be started or did not end in time.
    private func run(_ command: String, _ ask: Ask) async -> (status: Int32, output: Data)? {
        // Only a full path says which brain is meant.
        guard let brain, brain.hasPrefix("/"), let input = try? JSONEncoder().encode(ask),
            let running = try? spawn(URL(fileURLWithPath: brain), ["people", command], input)
        else { return nil }
        // The wait ends at the deadline whether or not the program does.
        let (answers, send) = AsyncStream<(status: Int32, output: Data)?>.makeStream()
        Task { send.yield(await running.result()) }
        let deadline = Task {
            try? await Task.sleep(for: Self.patience)
            send.yield(nil)
        }
        defer { deadline.cancel() }
        var waiting = answers.makeAsyncIterator()
        let first = await waiting.next() ?? nil
        if first == nil { running.terminate() }
        return first
    }
}
