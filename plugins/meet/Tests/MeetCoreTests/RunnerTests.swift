import Foundation
import Testing

@testable import MeetCore
@testable import brain_meet

/// brain meet's own runner, over a script that stands in for brain.
private func standIn(_ body: String, patience: Duration, spawn: @escaping Spawn = spawnProgram) throws -> BrainPeople {
    let script = FileManager.default.temporaryDirectory.appendingPathComponent("brain-\(UUID().uuidString)")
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
    let brain = try standIn("cat > /dev/null; echo '{\"verdict\":\"allow\"}'", patience: ample)
    #expect(await brain.mayRecord(crowd) == .allow)
}

@Test func `a brain that never reads is given up in time`() async throws {
    let brain = try standIn("exec sleep 60", patience: .milliseconds(200))
    let began = ContinuousClock.now
    #expect(await brain.mayRecord(crowd) == .failed)
    #expect(ContinuousClock.now - began < .seconds(30))
}

@Test func `a brain given up on is ended`() async throws {
    let note = FileManager.default.temporaryDirectory.appendingPathComponent("brain-pid-\(UUID().uuidString)")
    // Its start returns once the program has said it runs, so there is one to end.
    let brain = try standIn("echo $$ > '\(note.path)'; exec sleep 60", patience: .milliseconds(200)) { run in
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
    let brain = try standIn(
        "cat > /dev/null; printf '{\"verdict\":\"deny\",\"pids\":[\"'; head -c 300000 /dev/zero | tr '\\0' a; printf '\"]}'; exit 1",
        patience: ample)
    #expect(await brain.mayRecord(crowd) == .deny([String(repeating: "a", count: 300_000)]))
}
