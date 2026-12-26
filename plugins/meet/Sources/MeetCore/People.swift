import Foundation

/// What brain knows of the people named on a call.
public protocol People: Sendable {
    func mayRecord(_ names: [String]) async -> Verdict
    /// Tells brain these people asked never to be recorded. False when it could not be told.
    func noteDecline(_ names: [String]) async -> Bool
}

public enum Verdict: Equatable, Sendable {
    case allow
    /// The names it does not clear: they said no before, or it has lost its record.
    case deny([String])
    case failed
}

/// A program that was started.
public protocol Spawned: Sendable {
    /// Its exit status and what it wrote to stdout, once it has ended and its pipes are done with.
    func result() async -> (status: Int32, output: Data)
    func terminate()
}

/// One run of `brain people`. Only this file makes one, so whoever starts it can start nothing else.
public struct PeopleRun: Sendable {
    public let executable: URL
    public let arguments: [String]
    public let input: Data

    fileprivate init(brain: String, command: String, input: Data) {
        executable = URL(fileURLWithPath: brain)
        arguments = ["people", command]
        self.input = input
    }
}

/// Starts a run, with its input on its stdin.
public typealias Spawn = @Sendable (PeopleRun) throws -> Spawned

private struct Who: Encodable {
    var pid: String?
    let names: [String]
}

private struct Ask: Encodable {
    let scope = "record"
    var source: String?
    var evidence: String?
    let who: [Who]

    init(_ names: [String], source: String? = nil, evidence: String? = nil) {
        self.source = source
        self.evidence = evidence
        // Each name's place is its id, so the answer can say which of them said no.
        who = names.enumerated().map { Who(pid: String($0.offset), names: [$0.element]) }
    }
}

private struct Answer: Decodable {
    let verdict: String
    let pids: [String]?
}

/// `brain people`, asked on stdin, so a name is never in a process list, and answered on stdout.
/// Anything but a clear answer in time is no answer.
public struct BrainPeople: People {
    private let brain: String?
    private let patience: Duration
    private let keeping: Duration
    private let spawn: Spawn

    /// `patience` is how long a question may take, `keeping` how long a write may.
    public init(brain: String?, patience: Duration = .seconds(1), keeping: Duration = .seconds(10), spawn: @escaping Spawn) {
        self.brain = brain
        self.patience = patience
        self.keeping = keeping
        self.spawn = spawn
    }

    public func mayRecord(_ names: [String]) async -> Verdict {
        guard let (status, output) = await run("may-record", Ask(names), within: patience), let answer = try? JSONDecoder().decode(Answer.self, from: output)
        else { return .failed }
        switch (status, answer.verdict) {
        case (0, "allow"): return .allow
        case (1, "deny"):
            let denied = Set(answer.pids ?? [])
            let said = names.indices.filter { denied.contains(String($0)) }.map { names[$0] }
            return said.isEmpty ? .failed : .deny(said)
        default: return .failed
        }
    }

    public func noteDecline(_ names: [String]) async -> Bool {
        // The person using brain says it, on the others' word.
        await run("note-decline", Ask(names, source: "told", evidence: UUID().uuidString), within: keeping)?.status == 0
    }

    /// Its exit status and output, or nil when it could not be started or did not end in time.
    private func run(_ command: String, _ ask: Ask, within limit: Duration) async -> (status: Int32, output: Data)? {
        // Only a full path says which brain is meant.
        guard let brain, brain.hasPrefix("/"), let input = try? JSONEncoder().encode(ask) else { return nil }
        let (spawn, program) = (spawn, PeopleRun(brain: brain, command: command, input: input))
        // The limit covers the start, and a program given up on is ended, even when its start
        // returns only later.
        return try? await within(limit) {
            // Starting blocks its thread, so it is given one of its own: none of those the limit is
            // kept on.
            let running: Spawned = try await withCheckedThrowingContinuation { started in
                Thread.detachNewThread { started.resume(with: Result { try spawn(program) }) }
            }
            return await withTaskCancellationHandler {
                await running.result()
            } onCancel: {
                running.terminate()
            }
        }
    }
}

/// What `work` returns, or an error once `patience` has passed. Work given up on is cancelled and not
/// waited for.
private func within<T: Sendable>(_ patience: Duration, _ work: @escaping @Sendable () async throws -> T) async throws -> T {
    let (answers, send) = AsyncThrowingStream<T, Error>.makeStream()
    let working = Task {
        do { send.yield(try await work()) } catch { send.finish(throwing: error) }
    }
    let deadline = Task {
        try await Task.sleep(for: patience)
        send.finish(throwing: CancellationError())
    }
    defer {
        working.cancel()
        deadline.cancel()
    }
    var waiting = answers.makeAsyncIterator()
    guard let first = try await waiting.next() else { throw CancellationError() }
    return first
}
