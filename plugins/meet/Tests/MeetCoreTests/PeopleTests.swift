import Foundation
import Testing

@testable import MeetCore

/// A stand-in for `brain people`: answers as scripted, and keeps what it was started with.
private final class FakeBrain: @unchecked Sendable {
    private let lock = NSLock()
    private(set) var started: [(executable: String, arguments: [String], input: Data)] = []
    private(set) var terminated = 0
    var status: Int32 = 0
    var output = Data(#"{"verdict":"allow"}"#.utf8)
    var hangs = false
    var takes = Duration.zero

    private struct Running: Spawned {
        let brain: FakeBrain

        func result() async -> (status: Int32, output: Data) {
            if brain.hangs { try? await Task.sleep(for: .seconds(60)) }
            try? await Task.sleep(for: brain.takes)
            return (brain.status, brain.output)
        }

        func terminate() { brain.lock.withLock { brain.terminated += 1 } }
    }

    var spawn: Spawn {
        { run in
            self.lock.withLock { self.started.append((run.executable.path, run.arguments, run.input)) }
            return Running(brain: self)
        }
    }
}

/// Given as long as a busy machine needs: only the test of the limit sets a short one.
private func people(_ fake: FakeBrain, brain: String = "/usr/local/bin/brain") -> BrainPeople {
    BrainPeople(brain: brain, patience: .seconds(60), spawn: fake.spawn)
}

@Test func namesGoToBrainOnStdinNeverAsArguments() async throws {
    let fake = FakeBrain()
    #expect(await people(fake).mayRecord(["Sam Example", "Lee Example"]) == .allow)
    let run = try #require(fake.started.first)
    #expect(run.executable == "/usr/local/bin/brain")
    #expect(run.arguments == ["people", "may-record"])
    let asked = try #require(try JSONSerialization.jsonObject(with: run.input) as? NSDictionary)
    #expect(asked == ["scope": "record", "who": [["pid": "0", "names": ["Sam Example"]], ["pid": "1", "names": ["Lee Example"]]]])
}

@Test func aNoIsToldAsThePersonsOwnWord() async throws {
    let fake = FakeBrain()
    fake.output = Data()
    #expect(await people(fake).noteDecline(["Sam Example"]))
    let run = try #require(fake.started.first)
    #expect(run.arguments == ["people", "note-decline"])
    let told = try #require(try JSONSerialization.jsonObject(with: run.input) as? NSDictionary)
    // The evidence is an id, never words.
    let evidence = try #require(told["evidence"] as? String)
    #expect(UUID(uuidString: evidence) != nil)
    #expect(told == ["scope": "record", "source": "told", "evidence": evidence, "who": [["pid": "0", "names": ["Sam Example"]]]])
    fake.status = 3
    #expect(await !people(fake).noteDecline(["Sam Example"]))
}

/// A write waits on the disk and the daemon, so it is not held to the time a question is.
@Test func keepingANoIsGivenLongerThanAsking() async {
    let fake = FakeBrain()
    fake.output = Data()
    fake.takes = .milliseconds(500)
    let impatient = BrainPeople(brain: "/usr/local/bin/brain", patience: .milliseconds(100), spawn: fake.spawn)
    #expect(await impatient.noteDecline(["Sam Example"]))
}

@Test func aDenialNamesWhoSaidNo() async {
    let fake = FakeBrain()
    fake.status = 1
    fake.output = Data("{\"verdict\":\"deny\",\"pids\":[\"1\"]}\n".utf8)
    #expect(await people(fake).mayRecord(["Sam Example", "Lee Example"]) == .deny(["Lee Example"]))
}

@Test func anythingButAClearAnswerIsNone() async {
    let odd: [(Int32, String)] = [
        (3, ""), (2, #"{"verdict":"allow"}"#), (0, "allow"), (0, ""), (0, #"{"verdict":"deny"}"#),
        (1, #"{"verdict":"allow"}"#), (1, #"{"verdict":"deny"}"#), (1, #"{"verdict":"deny","pids":[]}"#), (0, "{\"verdict\":\"allow\"}\n{\"verdict\":\"allow\"}"),
    ]
    for (status, output) in odd {
        let fake = FakeBrain()
        fake.status = status
        fake.output = Data(output.utf8)
        #expect(await people(fake).mayRecord(["Sam Example"]) == .failed, "\(status) \(output)")
    }
    let missing = BrainPeople(brain: "/usr/local/bin/brain", spawn: { _ in throw CocoaError(.fileNoSuchFile) })
    #expect(await missing.mayRecord(["Sam Example"]) == .failed)
}

@Test func aBrainThatDoesNotAnswerIsGivenUpAndEnded() async {
    let fake = FakeBrain()
    fake.hangs = true
    // A question is not given the time a write is.
    let impatient = BrainPeople(brain: "/usr/local/bin/brain", patience: .milliseconds(100), keeping: .seconds(120), spawn: fake.spawn)
    #expect(await impatient.mayRecord(["Sam Example"]) == .failed)
    let latest = ContinuousClock.now + .seconds(60)
    while fake.terminated == 0 && ContinuousClock.now < latest { try? await Task.sleep(for: .milliseconds(2)) }
    #expect(fake.terminated == 1)
}

@Test func onlyAFullPathSaysWhichBrain() async {
    for brain in ["", "brain", "./brain"] {
        let fake = FakeBrain()
        #expect(await people(fake, brain: brain).mayRecord(["Sam Example"]) == .failed, "\(brain)")
        #expect(fake.started.isEmpty)
    }
}

@Test func theEnvironmentSaysWhereBrainIs() throws {
    let variables = ["BRAIN_NOTES": "/n", "BRAIN_WORK": "/w", "BRAIN_ME": "riley"]
    #expect(try #require(Env.from(variables)).brain == nil)
    #expect(try #require(Env.from(variables.merging(["BRAIN_BIN": "/b/brain"]) { $1 })).brain == "/b/brain")
}

@Test func aStartThatBlocksIsGivenUpOnAndEnded() async {
    let fake = FakeBrain()
    let start = DispatchSemaphore(value: 0)
    let blocked: Spawn = { run in
        _ = start.wait(timeout: .now() + 60)
        return try fake.spawn(run)
    }
    let impatient = BrainPeople(brain: "/usr/local/bin/brain", patience: .milliseconds(100), spawn: blocked)
    #expect(await impatient.mayRecord(["Sam Example"]) == .failed)
    #expect(fake.started.isEmpty)
    start.signal()
    let latest = ContinuousClock.now + .seconds(60)
    while fake.terminated == 0 && ContinuousClock.now < latest { try? await Task.sleep(for: .milliseconds(2)) }
    #expect(fake.terminated == 1)
}
