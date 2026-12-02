import Foundation

struct PeopleUnreadable: Error {}

/// Asks the people store through `brain people may-record`, the contract in the iPhone calls spec (Ruling 3). The
/// runner is the process: it is given the batch on stdin and returns the exit status and the line it printed.
public struct CommandPeople: People {
    public typealias Runner = @Sendable (Data) async throws -> (status: Int32, output: Data)

    private let run: Runner
    private let timeout: Duration

    public init(timeout: Duration = .seconds(1), run: @escaping Runner) {
        self.timeout = timeout
        self.run = run
    }

    public func answer(_ numbers: [String]) async throws -> [PersonAnswer] {
        let batch = ["scope": ["record", "ai"], "who": numbers.map { ["handle": ["kind": "phone", "value": $0]] }] as [String: Any]
        let input = try JSONSerialization.data(withJSONObject: batch)
        let (status, output) = try await withThrowingTaskGroup(of: (Int32, Data).self) { group in
            group.addTask { try await run(input) }
            group.addTask {
                try await Task.sleep(for: timeout)
                throw PeopleUnreadable()
            }
            defer { group.cancelAll() }
            return try await group.next()!
        }
        // Any exit but 0 is unreadable, and a line that is not the array asked for is too.
        guard status == 0, let rows = try? JSONDecoder().decode([Row].self, from: output), rows.count == numbers.count else {
            throw PeopleUnreadable()
        }
        return rows.map {
            PersonAnswer(
                isSelf: $0.isSelf, found: $0.found, name: $0.ai == "allow" ? $0.name : nil, recordAllowed: $0.record == "allow",
                aiAllowed: $0.ai == "allow")
        }
    }

    private struct Row: Decodable {
        let isSelf: Bool
        let found: Bool
        let name: String?
        let record: String
        let ai: String

        enum CodingKeys: String, CodingKey {
            case isSelf = "self", found, name, record, ai
        }
    }
}
