import Foundation
import Testing
import os

@testable import MeetCore
@testable import brain_meet

/// A folder for one test's stand-in and its notes, which the test removes.
private func scratch() throws -> URL {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("brain-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    return folder
}

/// brain meet's own runner, over a script that stands in for brain.
private func standIn(
    in folder: URL, _ body: String, patience: Duration, spawn: @escaping Spawn = spawnProgram
) throws -> BrainPeople {
    let script = folder.appendingPathComponent("brain")
    try Data("#!/bin/sh\n\(body)\n".utf8).write(to: script)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
    return BrainPeople(brain: script.path, patience: patience, spawn: spawn)
}

/// How long a stand-in is given to start and answer where speed is not the claim: a busy runner takes
/// seconds to start a new script.
private let ample = Duration.seconds(30)

/// More names than a pipe holds.
private let crowd = (0..<2000).map { Seat(pid: "\($0)", ok: true, here: true, label: String(repeating: "n", count: 100)) }

@Test func `the runner hands brain its input and takes its answer`() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let brain = try standIn(in: folder, "cat > /dev/null; echo '{\"verdict\":\"allow\"}'", patience: ample)
    #expect(await brain.mayRecord(crowd) == .allow)
}

@Test func `the runner answers though the shared dispatch queue is full`() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let brain = try standIn(in: folder, "cat > /dev/null; echo '{\"verdict\":\"allow\"}'", patience: ample)
    let full = DispatchSemaphore(value: 0)
    // More than the shared queue has threads for, so whatever is put on it next waits.
    let blockers = 128
    for _ in 0..<blockers { DispatchQueue.global().async { _ = full.wait(timeout: .now() + 60) } }
    defer { for _ in 0..<blockers { full.signal() } }
    #expect(await brain.mayRecord([crowd[0]]) == .allow)
}

/// What a program leaves behind may keep a pipe of its open after it is ended: here the one its answer
/// comes on, or the one its input goes down, with more than the pipe holds still to be written.
@Test(arguments: ["sleep 60 &", "exec 3<&0; sleep 60 >/dev/null &"])
func `a call of brain whose pipe stays open is the only one, however many reads ask`(keeps: String) async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let note = folder.appendingPathComponent("left")
    let left: @Sendable () -> pid_t? = {
        (try? String(contentsOf: note, encoding: .utf8)).flatMap { $0.hasSuffix("\n") ? pid_t($0.dropLast()) : nil }
    }
    // Whatever the program last left behind is ended, however the test ends.
    defer { if let pid = left() { kill(pid, SIGKILL) } }
    let (starts, returns) = (OSAllocatedUnfairLock(initialState: 0), OSAllocatedUnfairLock(initialState: 0))
    let brain = try standIn(in: folder, "\(keeps) echo $! > '\(note.path)'; exec sleep 60", patience: .milliseconds(200)) { run in
        starts.withLock { $0 += 1 }
        let child = try spawnProgram(run)
        let latest = ContinuousClock.now + ample
        while left() == nil, ContinuousClock.now < latest { usleep(10_000) }
        returns.withLock { $0 += 1 }
        return child
    }
    #expect(await brain.mayRecord(crowd) == .failed)
    #expect(await until { returns.withLock { $0 } == 1 })
    let kept = try #require(left())
    for _ in 0..<10 { #expect(await brain.mayRecord(crowd) == .failed) }
    #expect(starts.withLock { $0 } == 1)
    // Once the pipe is let go the call has ended, and the next read starts brain again.
    try FileManager.default.removeItem(at: note)
    kill(kept, SIGKILL)
    let latest = ContinuousClock.now + ample
    while starts.withLock({ $0 }) < 2, ContinuousClock.now < latest {
        _ = await brain.mayRecord(crowd)
        try await Task.sleep(for: .milliseconds(10))
    }
    #expect(starts.withLock { $0 } == 2)
    #expect(await until { returns.withLock { $0 } == 2 })
}

@Test func `a brain that never reads is given up in time`() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let brain = try standIn(in: folder, "exec sleep 60", patience: .milliseconds(200))
    let began = ContinuousClock.now
    #expect(await brain.mayRecord(crowd) == .failed)
    #expect(ContinuousClock.now - began < .seconds(30))
}

@Test func `a brain given up on is ended`() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let note = folder.appendingPathComponent("pid")
    // Its start returns once the program has said it runs, so there is one to end.
    let brain = try standIn(in: folder, "echo $$ > '\(note.path)'; exec sleep 60", patience: .milliseconds(200)) { run in
        let child = try spawnProgram(run)
        let latest = ContinuousClock.now + ample
        while (try? String(contentsOf: note, encoding: .utf8))?.hasSuffix("\n") != true, ContinuousClock.now < latest {
            usleep(10_000)
        }
        return child
    }
    #expect(await brain.mayRecord([crowd[0]]) == .failed)
    await until { (try? String(contentsOf: note, encoding: .utf8))?.hasSuffix("\n") == true }
    let pid = try #require(pid_t(try String(contentsOf: note, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))
    var running = true
    for _ in 0..<100 where running {
        running = kill(pid, 0) == 0
        if running { try await Task.sleep(for: .milliseconds(50)) }
    }
    #expect(!running)
}

@Test func `an answer longer than a pipe holds is read`() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let brain = try standIn(
        in: folder, "cat > /dev/null; printf '{\"verdict\":\"deny\",\"pids\":[\"'; head -c 300000 /dev/zero | tr '\\0' a; printf '\"]}'; exit 1",
        patience: ample)
    #expect(await brain.mayRecord(crowd) == .deny([String(repeating: "a", count: 300_000)]))
}
