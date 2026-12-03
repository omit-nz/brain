import Foundation
import Testing

@testable import MeetCore
@testable import brain_meet

/// brain meet's own runner, over a script that stands in for brain.
private func standIn(_ body: String, patience: Duration) throws -> BrainPeople {
    let script = FileManager.default.temporaryDirectory.appendingPathComponent("brain-\(UUID().uuidString)")
    try Data("#!/bin/sh\n\(body)\n".utf8).write(to: script)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
    return BrainPeople(brain: script.path, patience: patience, spawn: spawnProgram)
}

/// More names than a pipe holds.
private let crowd = (0..<2000).map { Seat(pid: "\($0)", ok: true, here: true, label: String(repeating: "n", count: 100)) }

@Test func `the runner hands brain its input and takes its answer`() async throws {
    let brain = try standIn("cat > /dev/null; echo '{\"verdict\":\"allow\"}'", patience: .seconds(20))
    #expect(await brain.mayRecord(crowd) == .allow)
}

@Test func `a brain that never reads is given up in time`() async throws {
    let brain = try standIn("exec sleep 8", patience: .milliseconds(200))
    let began = ContinuousClock.now
    #expect(await brain.mayRecord(crowd) == .failed)
    #expect(ContinuousClock.now - began < .seconds(6))
}

@Test func `a brain given up on is ended`() async throws {
    let note = FileManager.default.temporaryDirectory.appendingPathComponent("brain-pid-\(UUID().uuidString)")
    let brain = try standIn("echo $$ > '\(note.path)'; exec sleep 30", patience: .seconds(5))
    #expect(await brain.mayRecord([crowd[0]]) == .failed)
    let pid = try #require(pid_t(try String(contentsOf: note, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))
    var running = true
    for _ in 0..<100 where running {
        running = kill(pid, 0) == 0
        if running { try await Task.sleep(for: .milliseconds(50)) }
    }
    #expect(!running)
}

@Test func `an answer longer than a pipe holds is read`() async throws {
    let brain = try standIn(
        "cat > /dev/null; printf '{\"verdict\":\"deny\",\"pids\":[\"'; head -c 300000 /dev/zero | tr '\\0' a; printf '\"]}'; exit 1",
        patience: .seconds(5))
    #expect(await brain.mayRecord(crowd) == .deny([String(repeating: "a", count: 300_000)]))
}
