import Foundation
import os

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
    let patience: Duration
    private let brain: String?
    private let spawn: Spawn
    /// The commands whose start has not returned. One start of each is on its way at a time, so a
    /// start that never returns holds one thread, not one more at every read.
    private let starting = OSAllocatedUnfairLock(initialState: Set<String>())

    init(brain: String?, patience: Duration = .seconds(1), spawn: @escaping Spawn) {
        self.brain = brain
        self.patience = patience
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
        case (1, "deny"): return answer.pids.map(Verdict.deny) ?? .failed
        default: return .failed
        }
    }

    public func noteDecline(room: String, name: String) async -> Bool {
        await run("note-decline", Ask(source: "meet", evidence: room, who: [Who(names: [name])]))?.status == 0
    }

    /// Nil when the program could not be started or did not end in time, or an earlier start of the
    /// command is still on its way. The limit covers its start,
    /// and one given up on is ended, even when its start returns only later.
    private func run(_ command: String, _ ask: Ask) async -> (status: Int32, output: Data)? {
        // Only a full path says which brain is meant.
        guard let brain, brain.hasPrefix("/"), let input = try? JSONEncoder().encode(ask),
            starting.withLock({ $0.insert(command).inserted })
        else { return nil }
        let (spawn, starting, program) = (spawn, starting, PeopleRun(brain: brain, command: command, input: input))
        return try? await within(patience) {
            // Starting blocks its thread, so it is given one of its own: none of those the limit is
            // kept on, and no queue that other work can fill.
            let running: Spawned = try await withCheckedThrowingContinuation { started in
                Thread.detachNewThread {
                    let result = Result { try spawn(program) }
                    starting.withLock { _ = $0.remove(command) }
                    started.resume(with: result)
                }
            }
            return await withTaskCancellationHandler {
                await running.result()
            } onCancel: {
                running.terminate()
            }
        }
    }
}
