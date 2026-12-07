import Foundation

struct PeopleUnreadable: Error {}

/// Resumes a continuation once, whichever of the answer and the timeout comes first.
private final class Once<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Value, Error>?

    init(_ continuation: CheckedContinuation<Value, Error>) { self.continuation = continuation }

    func resume(_ result: Result<Value, Error>) {
        let taken = lock.withLock { () -> CheckedContinuation<Value, Error>? in
            defer { continuation = nil }
            return continuation
        }
        taken?.resume(with: result)
    }
}

/// Asks the people store through `brain people may-record`, as the people plan builds it: one request per scope, a JSON line per
/// person back, exit 0 for allow and 10 for deny. The runner is the process: it is given the batch on stdin and returns the exit
/// status and the line it printed. Any other exit, a line that is not the array asked for, or no answer within the timeout is
/// unreadable, which is never an answer.
public struct CommandPeople: People {
    public typealias Runner = @Sendable (Data) async throws -> (status: Int32, output: Data)

    private let run: Runner
    private let timeout: Duration

    public init(timeout: Duration = .seconds(1), run: @escaping Runner) {
        self.timeout = timeout
        self.run = run
    }

    public func answer(_ numbers: [String]) async throws -> [PersonAnswer] {
        let record = try await ask("record", numbers)
        let ai = try await ask("ai", numbers)
        return zip(record, ai).map { record, ai in
            PersonAnswer(
                isSelf: record.isSelf, found: record.found, name: ai.deny ? nil : record.name, recordAllowed: !record.deny,
                aiAllowed: !ai.deny)
        }
    }

    private func ask(_ scope: String, _ numbers: [String]) async throws -> [Row] {
        let batch = ["scope": scope, "who": numbers.map { ["names": [String](), "handles": [$0]] }] as [String: Any]
        let input = try JSONSerialization.data(withJSONObject: batch)
        let (status, output): (Int32, Data) = try await withCheckedThrowingContinuation { continuation in
            let once = Once(continuation)
            // The process may not answer to a cancel, so the timeout does not wait for it.
            let work = Task {
                do {
                    let done = try await run(input)
                    once.resume(.success((done.status, done.output)))
                } catch { once.resume(.failure(PeopleUnreadable())) }
            }
            // A timer thread of its own, so a pool full of waiting calls cannot delay it.
            DispatchQueue.global().asyncAfter(deadline: .now() + .nanoseconds(Int(timeout.components.seconds * 1_000_000_000 + timeout.components.attoseconds / 1_000_000_000))) {
                work.cancel()
                once.resume(.failure(PeopleUnreadable()))
            }
        }
        guard status == 0 || status == 10, let rows = try? JSONDecoder().decode([Row].self, from: output), rows.count == numbers.count else {
            throw PeopleUnreadable()
        }
        return rows
    }

    private struct Row: Decodable {
        let deny: Bool
        let isSelf: Bool
        let found: Bool
        let name: String?

        enum CodingKeys: String, CodingKey {
            case deny, isSelf = "self", found, name
        }
    }
}
