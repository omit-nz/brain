import Foundation
import Testing
import os

@testable import MeetCore

private let pid = "0123456789abcdef0123456789abcdef"
private let sam = Seat(pid: pid, ok: true, here: true, label: "Sam Example")

/// A stand-in for `brain people`: answers as scripted, and keeps what it was started with.
final class FakePeople: @unchecked Sendable {
    private let lock = NSLock()
    private(set) var started: [(executable: String, arguments: [String], input: Data)] = []
    private(set) var terminated = 0
    private(set) var ended = 0
    var status: Int32 = 0
    var output = Data(#"{"verdict":"allow"}"#.utf8)
    var sleeps = Duration.zero

    private struct Running: Spawned {
        let people: FakePeople

        /// Ends when the program does, whatever is done to whoever waits for it.
        func result() async -> (status: Int32, output: Data) {
            let wait = people.sleeps / .seconds(1)
            // One that answers at once takes no turn on a queue a busy machine is slow to give.
            if wait > 0 {
                await withCheckedContinuation { continuation in
                    Thread.detachNewThread {
                        Thread.sleep(forTimeInterval: wait)
                        continuation.resume()
                    }
                }
            }
            people.lock.withLock { people.ended += 1 }
            return (people.status, people.output)
        }

        func terminate() { people.lock.withLock { people.terminated += 1 } }
    }

    var spawn: Spawn {
        { run in
            self.lock.withLock { self.started.append((run.executable.path, run.arguments, run.input)) }
            return Running(people: self)
        }
    }
}

private func json(_ data: Data) throws -> NSDictionary {
    try #require(try JSONSerialization.jsonObject(with: data) as? NSDictionary)
}

private func contract(_ name: String) throws -> NSDictionary {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Fixtures/consent-contract.json")
    let all = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    return try #require((all["people"] as? [String: Any])?[name] as? NSDictionary)
}

/// Asks until `started`: brain is not asked again until the question before has ended.
private func ask(_ people: BrainPeople, until started: @Sendable () -> Bool) async -> Bool {
    let latest = ContinuousClock.now + .seconds(60)
    while !started() && ContinuousClock.now < latest {
        _ = await people.mayRecord([sam])
        try? await Task.sleep(for: .milliseconds(2))
    }
    return started()
}

/// Brain people over `fake`, given as long as a busy machine needs: only a test of the limit sets a
/// short one.
func brainPeople(_ fake: FakePeople, brain: String? = "/usr/local/bin/brain") -> BrainPeople {
    BrainPeople(brain: brain, patience: .seconds(60), spawn: fake.spawn)
}

@Test func people_absent_records_on_meet_consent_alone() {
    let fake = FakePeople()
    let env = ["BRAIN_NOTES": "/n", "BRAIN_WORK": "/w", "BRAIN_ME": "robin", "BRAIN_BIN": "/usr/local/bin/brain"]
    #expect(BrainPeople(Env.from(env)!, terminal: FakeTerminal(), spawn: fake.spawn) == nil)
    #expect(BrainPeople(Env.from(env.merging(["BRAIN_PEOPLE": "0"]) { $1 })!, terminal: FakeTerminal(), spawn: fake.spawn) == nil)
    #expect(BrainPeople(Env.from(env.merging(["BRAIN_PEOPLE": "1"]) { $1 })!, terminal: FakeTerminal(), spawn: fake.spawn) != nil)
    #expect(fake.started.isEmpty)
}

@Test func people_allow_keeps_recording() async throws {
    let fake = FakePeople()
    #expect(await brainPeople(fake).mayRecord([sam]) == .allow)
    let run = try #require(fake.started.first)
    #expect(run.executable == "/usr/local/bin/brain")
    #expect(try json(run.input) == contract("may_record_in"))
}

@Test func people_deny_stops_as_guest_declined() async {
    let fake = FakePeople()
    fake.status = 1
    fake.output = Data("{\"verdict\":\"deny\",\"pids\":[\"\(pid)\"]}\n".utf8)
    #expect(await brainPeople(fake).mayRecord([sam]) == .deny([pid]))
}

@Test func people_timeout_stops_as_unreachable() async {
    let fake = FakePeople()
    fake.sleeps = .seconds(60)
    #expect(await BrainPeople(brain: "/usr/local/bin/brain", patience: .milliseconds(100), spawn: fake.spawn).mayRecord([sam]) == .failed)
    // Answered while the program was still running, and the program told to stop.
    #expect(fake.ended == 0)
    await until { fake.terminated == 1 }
    #expect(fake.terminated == 1)
}

@Test func `brains slow to start are given up at the limit, and ended once they have started`() async {
    let fake = FakePeople()
    let start = DispatchSemaphore(value: 0)
    let spawn: Spawn = { run in
        // Held until every answer is in; a caller that waits for a start gets it after a minute.
        _ = start.wait(timeout: .now() + 60)
        return try fake.spawn(run)
    }
    // One more than the limit's pool has threads, so starts made on it would leave the limit none.
    let asked = ProcessInfo.processInfo.activeProcessorCount + 1
    await withTaskGroup(of: Verdict.self) { group in
        for _ in 0..<asked {
            let people = BrainPeople(brain: "/usr/local/bin/brain", patience: .milliseconds(100), spawn: spawn)
            group.addTask { await people.mayRecord([sam]) }
        }
        for await verdict in group { #expect(verdict == .failed) }
    }
    #expect(fake.started.isEmpty)
    for _ in 0..<asked { start.signal() }
    await until { fake.terminated == asked }
    #expect(fake.started.count == asked)
    #expect(fake.terminated == asked)
}

@Test func `a brain is started though the shared dispatch queue is full`() async {
    let fake = FakePeople()
    let full = DispatchSemaphore(value: 0)
    // More than the shared queue has threads for, so whatever is put on it next waits.
    let blockers = 128
    for _ in 0..<blockers { DispatchQueue.global().async { _ = full.wait(timeout: .now() + 60) } }
    defer { for _ in 0..<blockers { full.signal() } }
    // The stand-in takes a moment to end, which it must not spend waiting on that queue either.
    fake.sleeps = .milliseconds(1)
    let people = BrainPeople(brain: "/usr/local/bin/brain", patience: .seconds(10), spawn: fake.spawn)
    #expect(await people.mayRecord([sam]) == .allow)
}

@Test func `a brain that never starts holds one start of may-record, however many reads ask`() async {
    let fake = FakePeople()
    let start = DispatchSemaphore(value: 0)
    let begun = OSAllocatedUnfairLock(initialState: 0)
    let people = BrainPeople(brain: "/usr/local/bin/brain", patience: .milliseconds(100)) { run in
        begun.withLock { $0 += 1 }
        _ = start.wait(timeout: .now() + 60)
        return try fake.spawn(run)
    }
    for _ in 0..<10 { #expect(await people.mayRecord([sam]) == .failed) }
    await until { begun.withLock { $0 } >= 1 }
    #expect(begun.withLock { $0 } == 1)
    // The start that hung is ended once it returns, and the next read starts brain again.
    for _ in 0..<2 { start.signal() }
    #expect(await until { fake.terminated == 1 })
    #expect(await ask(people) { begun.withLock { $0 } >= 2 })
    #expect(begun.withLock { $0 } == 2)
}

@Test func `a decline note is told while earlier starts of brain hang`() async {
    let fake = FakePeople()
    let start = DispatchSemaphore(value: 0)
    let begun = OSAllocatedUnfairLock(initialState: 0)
    let people = BrainPeople(brain: "/usr/local/bin/brain", patience: .seconds(60)) { run in
        // The first two starts hang until the later note has been told.
        let nth = begun.withLock { begun in
            begun += 1
            return begun
        }
        if nth <= 2 { _ = start.wait(timeout: .now() + 60) }
        return try fake.spawn(run)
    }
    async let read = people.mayRecord([sam])
    #expect(await until { begun.withLock { $0 } == 1 })
    async let earlier = people.noteDecline(room: "abcdefghijklmnopqrst", name: "Lee Example")
    #expect(await until { begun.withLock { $0 } == 2 })
    // A guest's no is told once, so a note waits on no other start: not a read's, not an earlier note's.
    #expect(await people.noteDecline(room: "abcdefghijklmnopqrst", name: "Sam Example"))
    #expect(fake.started.count == 1)
    for _ in 0..<2 { start.signal() }
    _ = await (read, earlier)
}

@Test func `a question brain has not finished is said once, and once again for the next`() async throws {
    let fake = FakePeople()
    let start = DispatchSemaphore(value: 0)
    let terminal = FakeTerminal()
    let begun = OSAllocatedUnfairLock(initialState: 0)
    let env = try #require(Env.from(["BRAIN_NOTES": "/n", "BRAIN_WORK": "/w", "BRAIN_ME": "robin", "BRAIN_BIN": "/usr/local/bin/brain", "BRAIN_PEOPLE": "1"]))
    let people = try #require(
        BrainPeople(env, terminal: terminal) { run in
            begun.withLock { $0 += 1 }
            _ = start.wait(timeout: .now() + 60)
            return try fake.spawn(run)
        })
    let line = "brain people has not finished an earlier question, so nothing is recorded until it has."
    #expect(await people.mayRecord([sam]) == .failed)
    #expect(terminal.said == [])
    for _ in 0..<3 { #expect(await people.mayRecord([sam]) == .failed) }
    // A note is refused for no start, so it says nothing.
    #expect(await !people.noteDecline(room: "abcdefghijklmnopqrst", name: "Lee Example"))
    #expect(terminal.said == [line])
    for _ in 0..<2 { start.signal() }
    #expect(await until { fake.terminated == 2 })
    #expect(await ask(people) { begun.withLock { $0 } >= 3 })
    for _ in 0..<3 { #expect(await people.mayRecord([sam]) == .failed) }
    #expect(terminal.said == [line, line])
    start.signal()
    #expect(await until { fake.terminated == 3 })
}

@Test func `a brain that could not be started is started again at the next read`() async {
    let fake = FakePeople()
    let gone = OSAllocatedUnfairLock(initialState: true)
    let people = BrainPeople(brain: "/usr/local/bin/brain", patience: .seconds(60)) { run in
        if gone.withLock({ gone in
            defer { gone = false }
            return gone
        }) {
            throw CocoaError(.fileNoSuchFile)
        }
        return try fake.spawn(run)
    }
    #expect(await people.mayRecord([sam]) == .failed)
    #expect(await people.mayRecord([sam]) == .allow)
}

@Test func people_garbage_or_exit_2_stops_as_unreachable() async {
    let odd: [(Int32, String)] = [
        (2, #"{"verdict":"allow"}"#), (0, "allow"), (0, ""), (0, #"{"verdict":"deny","pids":[]}"#),
        (1, #"{"verdict":"allow"}"#), (1, #"{"verdict":"deny"}"#), (0, "{\"verdict\":\"allow\"}\n{\"verdict\":\"allow\"}"),
    ]
    for (status, output) in odd {
        let fake = FakePeople()
        fake.status = status
        fake.output = Data(output.utf8)
        #expect(await brainPeople(fake).mayRecord([sam]) == .failed, "\(status) \(output)")
    }
    let missing = BrainPeople(brain: "/usr/local/bin/brain", spawn: { _ in throw CocoaError(.fileNoSuchFile) })
    #expect(await missing.mayRecord([sam]) == .failed)
}

@Test func people_input_is_stdin_never_argv() async throws {
    let fake = FakePeople()
    let people = brainPeople(fake)
    _ = await people.mayRecord([sam])
    fake.status = 0
    _ = await people.noteDecline(room: "abcdefghijklmnopqrst", name: "Lee Example")
    #expect(fake.started.map(\.arguments) == [["people", "may-record"], ["people", "note-decline"]])
    #expect(try json(fake.started[1].input) == contract("note_decline_in"))
}

@Test func `BRAIN_PEOPLE with no usable brain is never clean`() async {
    for brain in [nil, "", "brain", "bin/brain", "./brain"] {
        let fake = FakePeople()
        #expect(await brainPeople(fake, brain: brain).mayRecord([sam]) == .failed, "\(brain ?? "unset")")
        #expect(fake.started.isEmpty)
    }
}

@Test func `nobody with a label is nobody to ask about`() async {
    let fake = FakePeople()
    let others = [Seat(pid: "b", ok: true, here: false, label: "Gone Example"), Seat(pid: "c", ok: true, here: true, label: nil)]
    #expect(await brainPeople(fake).mayRecord(others) == .allow)
    #expect(fake.started.isEmpty)
}
