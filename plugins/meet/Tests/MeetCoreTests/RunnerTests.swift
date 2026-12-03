import Foundation
import Testing
import os

@testable import MeetCore
@testable import brain_meet

/// A folder for one test's script that stands in for brain. What the script leaves running calls
/// `linger`, which ends once the folder is gone, or runs out after three minutes and says so:
/// no test signals a process to clean up after itself. Its sleeps hold none of the pipes, so one stays
/// open only for as long as a shell that was told to keep it lives.
private struct StandIn {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("brain-\(UUID().uuidString)")
    /// A pid a line, as a script lists the ones its test asks about.
    var list: URL { folder.appendingPathComponent("pids") }

    init() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    }

    func pids() -> [pid_t] {
        let lines = (try? String(contentsOf: list, encoding: .utf8))?.split(separator: "\n", omittingEmptySubsequences: false)
        // What follows the last newline is not a whole line yet.
        return (lines ?? []).dropLast().compactMap { pid_t($0) }
    }

    /// brain meet's own runner, over the script.
    func brain(_ body: String, patience: Duration, spawn: @escaping Spawn = spawnProgram) throws -> BrainPeople {
        let script = folder.appendingPathComponent("brain")
        let linger = #"linger() { n=0; while [ -e "$0" ] && [ $n -lt 1800 ]; do sleep 0.1 <&- >&- 3<&-; n=$((n+1)); done; [ $n -lt 1800 ] || : > "$0.ran-out"; }"#
        try Data("#!/bin/sh\n\(linger)\n\(body)\n".utf8).write(to: script)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        return BrainPeople(brain: script.path, patience: patience, spawn: spawn)
    }

    /// Something lingered until its time was up: nobody ended it, and its folder was still there.
    var ranOut: Bool { FileManager.default.fileExists(atPath: folder.appendingPathComponent("brain.ran-out").path) }

    func end() {
        try? FileManager.default.removeItem(at: folder)
    }
}

/// How long a stand-in is given to start and answer where speed is not the claim: a busy runner takes
/// seconds to start a new script.
private let ample = Duration.seconds(30)

/// More names than a pipe holds.
private let crowd = (0..<2000).map { Seat(pid: "\($0)", ok: true, here: true, label: String(repeating: "n", count: 100)) }

@Test func `the runner hands brain its input and takes its answer`() async throws {
    let script = try StandIn()
    defer { script.end() }
    let brain = try script.brain("cat > /dev/null; echo '{\"verdict\":\"allow\"}'", patience: ample)
    #expect(await brain.mayRecord(crowd) == .allow)
}

@Test func `the runner answers though the shared dispatch queue is full`() async throws {
    let script = try StandIn()
    defer { script.end() }
    let brain = try script.brain("cat > /dev/null; echo '{\"verdict\":\"allow\"}'", patience: ample)
    let full = DispatchSemaphore(value: 0)
    // More than the shared queue has threads for, so whatever is put on it next waits.
    let blockers = 128
    for _ in 0..<blockers { DispatchQueue.global().async { _ = full.wait(timeout: .now() + 60) } }
    defer { for _ in 0..<blockers { full.signal() } }
    #expect(await brain.mayRecord([crowd[0]]) == .allow)
}

/// What a program leaves behind may keep a pipe of its open after it is ended: here the one its answer
/// comes on, or the one its input goes down, with more than the pipe holds still to be written.
@Test(arguments: ["linger &", "exec 3<&0; linger >/dev/null &"])
func `a call of brain whose pipe stays open is the only one, however many reads ask`(keeps: String) async throws {
    let script = try StandIn()
    defer { script.end() }
    let (starts, returns) = (OSAllocatedUnfairLock(initialState: 0), OSAllocatedUnfairLock(initialState: 0))
    let body = "echo $$ >> '\(script.list.path)'; \(keeps) echo $! >> '\(script.list.path)'; linger"
    let brain = try script.brain(body, patience: .milliseconds(200)) { run in
        let started = starts.withLock { count in
            count += 1
            return count
        }
        let child = try spawnProgram(run)
        // Each start lists two: the program, then what it leaves behind.
        let latest = ContinuousClock.now + ample
        while script.pids().count < 2 * started, ContinuousClock.now < latest { usleep(10_000) }
        returns.withLock { $0 += 1 }
        return child
    }
    #expect(await brain.mayRecord(crowd) == .failed)
    #expect(await until { returns.withLock { $0 } == 1 })
    let listed = script.pids()
    let (program, kept) = (try #require(listed.first), try #require(listed.dropFirst().first))
    #expect(await until { kill(program, 0) != 0 })
    // Read on for a second after the program has gone: a call wrongly ended with it is seen ended.
    for _ in 0..<20 {
        #expect(await brain.mayRecord(crowd) == .failed)
        try await Task.sleep(for: .milliseconds(50))
    }
    #expect(starts.withLock { $0 } == 1)
    // Once the pipe is let go the call has ended, and the next read starts brain again.
    kill(kept, SIGKILL)
    let latest = ContinuousClock.now + ample
    while starts.withLock({ $0 }) < 2, ContinuousClock.now < latest {
        _ = await brain.mayRecord(crowd)
        try await Task.sleep(for: .milliseconds(10))
    }
    #expect(starts.withLock { $0 } == 2)
    #expect(await until { returns.withLock { $0 } == 2 })
    #expect(script.pids().count == 4)
}

@Test func `a brain that never reads is given up in time`() async throws {
    let script = try StandIn()
    defer { script.end() }
    let brain = try script.brain("linger", patience: .milliseconds(200))
    #expect(await brain.mayRecord(crowd) == .failed)
    // Answered while the program was still there, not once it had run out.
    #expect(!script.ranOut)
}

@Test func `a brain given up on is ended`() async throws {
    let script = try StandIn()
    defer { script.end() }
    // Its start returns once the program is listed, so there is one to end.
    // It ignores the polite signal, so only one that cannot be ignored ends it.
    let brain = try script.brain("trap '' TERM; echo $$ >> '\(script.list.path)'; linger", patience: .milliseconds(200)) { run in
        let child = try spawnProgram(run)
        let latest = ContinuousClock.now + ample
        while script.pids().isEmpty, ContinuousClock.now < latest { usleep(10_000) }
        return child
    }
    #expect(await brain.mayRecord([crowd[0]]) == .failed)
    #expect(await until { !script.pids().isEmpty })
    let pid = try #require(script.pids().first)
    #expect(await until { kill(pid, 0) != 0 })
    #expect(!script.ranOut)
}

@Test func `an answer longer than a pipe holds is read`() async throws {
    let script = try StandIn()
    defer { script.end() }
    let brain = try script.brain(
        "cat > /dev/null; printf '{\"verdict\":\"deny\",\"pids\":[\"'; head -c 300000 /dev/zero | tr '\\0' a; printf '\"]}'; exit 1",
        patience: ample)
    #expect(await brain.mayRecord(crowd) == .deny([String(repeating: "a", count: 300_000)]))
}
