import Foundation
import MeetCore

/// One started program: its stdin written and closed, its stdout read once it has ended.
private final class Child: Spawned, @unchecked Sendable {
    private let process: Process
    private let output: Pipe
    private let ended: AsyncStream<Int32>

    init(_ executable: URL, _ arguments: [String], _ input: Data) throws {
        // A program that ends without reading must not end this one with it.
        signal(SIGPIPE, SIG_IGN)
        let process = Process()
        let stdin = Pipe()
        let output = Pipe()
        process.executableURL = executable
        process.arguments = arguments
        process.standardInput = stdin
        process.standardOutput = output
        // What it might say of a person goes nowhere.
        process.standardError = FileHandle.nullDevice
        ended = AsyncStream { continuation in
            process.terminationHandler = {
                continuation.yield($0.terminationStatus)
                continuation.finish()
            }
        }
        self.process = process
        self.output = output
        try process.run()
        try? stdin.fileHandleForWriting.write(contentsOf: input)
        try? stdin.fileHandleForWriting.close()
    }

    func result() async -> (status: Int32, output: Data) {
        for await status in ended {
            return (status, (try? output.fileHandleForReading.readToEnd()) ?? Data())
        }
        return (-1, Data())
    }

    /// Ends it for certain, since nothing waits for one that will not go.
    func terminate() {
        if process.isRunning { kill(process.processIdentifier, SIGKILL) }
    }
}

@Sendable func spawnProgram(_ executable: URL, _ arguments: [String], _ input: Data) throws -> Spawned {
    try Child(executable, arguments, input)
}
