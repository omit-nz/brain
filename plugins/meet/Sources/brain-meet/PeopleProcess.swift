import Foundation
import MeetCore

/// One started program: its stdin written and closed, its stdout read as it comes. Both pipes are
/// worked off the caller's task, so neither a program that does not read nor one that writes at
/// length holds up whoever waits with a limit.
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
        let (ends, end) = AsyncStream<Int32>.makeStream()
        process.terminationHandler = {
            end.yield($0.terminationStatus)
            end.finish()
        }
        try process.run()
        self.process = process
        let (writing, reading) = (stdin.fileHandleForWriting, stdout.fileHandleForReading)
        DispatchQueue.global().async {
            try? writing.write(contentsOf: run.input)
            try? writing.close()
        }
        let (reads, read) = AsyncStream<Data>.makeStream()
        DispatchQueue.global().async {
            read.yield((try? reading.readToEnd()) ?? Data())
            read.finish()
        }
        outcome = Task {
            var status: Int32 = -1
            var output = Data()
            for await code in ends { status = code }
            for await data in reads { output = data }
            return (status, output)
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
