import Foundation
import MeetCore

/// One started program: its stdin written and closed, its stdout read as it comes. Each pipe has a
/// thread of its own, so neither a program that does not read nor one that writes at length holds up
/// whoever waits with a limit, and no queue that other work can fill holds up the answer.
private final class Child: Spawned, @unchecked Sendable {
    private let process: Process
    private let outcome: Task<(status: Int32, output: Data), Never>

    init(_ run: PeopleRun) throws {
        // A program that ends without reading must not end this one with it.
        signal(SIGPIPE, SIG_IGN)
        let process = Process()
        let stdin = Pipe()
        let stdout = Pipe()
        process.executableURL = run.executable
        process.arguments = run.arguments
        process.standardInput = stdin
        process.standardOutput = stdout
        // What it might say of a person goes nowhere.
        process.standardError = FileHandle.nullDevice
        try process.run()
        self.process = process
        let (writing, reading) = (stdin.fileHandleForWriting, stdout.fileHandleForReading)
        let written = DispatchSemaphore(value: 0)
        Thread.detachNewThread {
            try? writing.write(contentsOf: run.input)
            try? writing.close()
            written.signal()
        }
        let (answers, answer) = AsyncStream<(status: Int32, output: Data)>.makeStream()
        Thread.detachNewThread {
            let output = (try? reading.readToEnd()) ?? Data()
            process.waitUntilExit()
            // Done with only once the input is too, so nothing is left working either pipe.
            written.wait()
            answer.yield((process.terminationStatus, output))
            answer.finish()
        }
        outcome = Task {
            var last: (status: Int32, output: Data) = (-1, Data())
            for await ended in answers { last = ended }
            return last
        }
    }

    func result() async -> (status: Int32, output: Data) {
        await outcome.value
    }

    /// Ends it for certain, since nothing waits for one that will not go.
    func terminate() {
        if process.isRunning { kill(process.processIdentifier, SIGKILL) }
    }
}

@Sendable func spawnProgram(_ run: PeopleRun) throws -> Spawned {
    try Child(run)
}
