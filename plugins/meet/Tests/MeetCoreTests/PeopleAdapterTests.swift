import Foundation
import Testing

@testable import MeetCore

private final class Seen: @unchecked Sendable {
    private let lock = NSLock()
    private var inputs: [Data] = []
    func add(_ new: Data) { lock.withLock { inputs.append(new) } }
    var all: [[String: Any]] {
        lock.withLock { inputs.compactMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } }
    }
}

/// The people command, by scope: what each prints, and the exit code it ends with.
private func people(
    record: String, ai: String? = nil, recordStatus: Int32 = 0, aiStatus: Int32 = 0, timeout: Duration = .seconds(1), seen: Seen = Seen()
) -> CommandPeople {
    CommandPeople(timeout: timeout) { input in
        seen.add(input)
        let scope = (try? JSONSerialization.jsonObject(with: input) as? [String: Any])?["scope"] as? String
        return scope == "record" ? (recordStatus, Data(record.utf8)) : (aiStatus, Data((ai ?? record).utf8))
    }
}

private func row(deny: Bool = false, isSelf: Bool = false, found: Bool = true, name: String? = nil) -> String {
    #"{"deny": \#(deny), "why": null, "self": \#(isSelf), "found": \#(found), "name": \#(name.map { "\"\($0)\"" } ?? "null")}"#
}

private let two = "[\(row(isSelf: true, name: "Robin")), \(row(name: "Ana Example"))]"

@Test func theBatchAsksBothScopesWithOneEntryPerNumber() async throws {
    let seen = Seen()
    _ = try await people(record: two, seen: seen).answer(["+64215550100", "+64215550123"])
    #expect(seen.all.compactMap { $0["scope"] as? String } == ["record", "ai"])
    let who = try #require(seen.all[0]["who"] as? [[String: Any]])
    #expect(who.compactMap { ($0["handles"] as? [String])?.first } == ["+64215550100", "+64215550123"])
    #expect(who.allSatisfy { ($0["names"] as? [String]) == [] })
}

@Test func aSelfHandleIsFlaggedSelf() async throws {
    let answers = try await people(record: two).answer(["+64215550100", "+64215550123"])
    #expect(answers.map(\.isSelf) == [true, false])
}

@Test func theAnswerArrayMatchesTheBatchInLengthAndOrder() async throws {
    let answers = try await people(record: two).answer(["+64215550100", "+64215550123"])
    #expect(answers.map(\.name) == ["Robin", "Ana Example"])
    await #expect(throws: PeopleUnreadable.self) { try await people(record: two).answer(["+64215550100"]) }
}

@Test func aDenyOnAiReturnsNoNameAndKeepsRecordAllowed() async throws {
    let line = "[\(row(name: "Client Co"))]"
    let deny = "[\(row(deny: true, name: "Client Co"))]"
    let answer = try await people(record: line, ai: deny, aiStatus: 10).answer(["+64215550123"])[0]
    #expect(answer.name == nil && !answer.aiAllowed && answer.recordAllowed)
}

@Test func aRecordDenyIsNotAllowedAndTenIsNotUnreadable() async throws {
    let deny = "[\(row(deny: true, name: "Ana"))]"
    let answer = try await people(record: deny, ai: "[\(row(name: "Ana"))]", recordStatus: 10).answer(["+64215550123"])[0]
    #expect(answer.recordAllowed == false && answer.aiAllowed)
}

@Test func aNotFoundPersonIsSaidSo() async throws {
    let answer = try await people(record: "[\(row(found: false))]").answer(["+64215550199"])[0]
    #expect(!answer.found && answer.recordAllowed)
}

@Test func anExitOtherThanZeroOrTenIsUnreadable() async {
    for status in [Int32(1), 2, 127] {
        await #expect(throws: PeopleUnreadable.self) { try await people(record: two, recordStatus: status).answer(["+64215550100", "+64215550123"]) }
    }
}

@Test func aLineThatDoesNotParseIsUnreadable() async {
    await #expect(throws: PeopleUnreadable.self) { try await people(record: "allow").answer(["+64215550123"]) }
}

@Test func aTimeoutIsUnreadableEvenWhenTheProcessCannotBeCancelled() async {
    let stuck = CommandPeople(timeout: .milliseconds(50)) { _ in
        usleep(6_000_000)
        return (0, Data(two.utf8))
    }
    let started = Date()
    await #expect(throws: PeopleUnreadable.self) { try await stuck.answer(["+64215550100", "+64215550123"]) }
    #expect(Date().timeIntervalSince(started) < 4)
}
