import Foundation
import Testing

@testable import MeetCore

private func people(_ line: String, status: Int32 = 0, timeout: Duration = .seconds(1), seen: Seen = Seen()) -> CommandPeople {
    CommandPeople(timeout: timeout) { input in
        seen.set(input)
        return (status, Data(line.utf8))
    }
}

private final class Seen: @unchecked Sendable {
    private let lock = NSLock()
    private var data = Data()
    func set(_ new: Data) { lock.withLock { data = new } }
    var text: String { lock.withLock { String(decoding: data, as: UTF8.self) } }
}

private let two = """
    [{"self": true, "found": true, "name": "Robin", "record": "allow", "ai": "allow"},
     {"self": false, "found": true, "name": "Ana Example", "record": "allow", "ai": "allow"}]
    """

@Test func theBatchAsksBothScopesWithOneEntryPerNumber() async throws {
    let seen = Seen()
    _ = try await people(two, seen: seen).answer(["+64215550100", "+64215550123"])
    let json = try #require(JSONSerialization.jsonObject(with: Data(seen.text.utf8)) as? [String: Any])
    #expect(json["scope"] as? [String] == ["record", "ai"])
    let who = try #require(json["who"] as? [[String: [String: String]]])
    #expect(who.map { $0["handle"]?["value"] } == ["+64215550100", "+64215550123"])
    #expect(who.allSatisfy { $0["handle"]?["kind"] == "phone" })
}

@Test func aSelfHandleIsFlaggedSelf() async throws {
    let answers = try await people(two).answer(["+64215550100", "+64215550123"])
    #expect(answers.map(\.isSelf) == [true, false])
}

@Test func theAnswerArrayMatchesTheBatchInLengthAndOrder() async throws {
    let answers = try await people(two).answer(["+64215550100", "+64215550123"])
    #expect(answers.map(\.name) == ["Robin", "Ana Example"])
    await #expect(throws: PeopleUnreadable.self) { try await people(two).answer(["+64215550100"]) }
}

@Test func aDenyOnAiReturnsNoName() async throws {
    let line = #"[{"self": false, "found": true, "name": "Client Co", "record": "allow", "ai": "deny"}]"#
    let answer = try await people(line).answer(["+64215550123"])[0]
    #expect(answer.name == nil && !answer.aiAllowed && answer.recordAllowed)
}

@Test func aRecordDenyIsNotAllowed() async throws {
    let line = #"[{"self": false, "found": true, "name": "Ana", "record": "deny", "ai": "allow"}]"#
    #expect(try await people(line).answer(["+64215550123"])[0].recordAllowed == false)
}

@Test func anExitOtherThanZeroIsUnreadable() async {
    await #expect(throws: PeopleUnreadable.self) { try await people(two, status: 1).answer(["+64215550100", "+64215550123"]) }
}

@Test func aLineThatDoesNotParseIsUnreadable() async {
    await #expect(throws: PeopleUnreadable.self) { try await people("allow").answer(["+64215550123"]) }
}

@Test func aTimeoutIsUnreadable() async {
    let slow = CommandPeople(timeout: .milliseconds(50)) { _ in
        try await Task.sleep(for: .seconds(5))
        return (0, Data(two.utf8))
    }
    let started = Date()
    await #expect(throws: PeopleUnreadable.self) { try await slow.answer(["+64215550100", "+64215550123"]) }
    #expect(Date().timeIntervalSince(started) < 2)
}
