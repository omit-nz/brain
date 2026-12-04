import Foundation
import MeetCore

/// The people store, asked through the `brain` that started this run. A process that does not answer in time is ended.
private func brainPeople(_ brain: URL) -> CommandPeople {
    CommandPeople { input in
        let process = Process()
        process.executableURL = brain
        process.arguments = ["people", "may-record"]
        let stdin = Pipe(), stdout = Pipe()
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        return try await withTaskCancellationHandler {
            try process.run()
            return try await Task.detached {
                try stdin.fileHandleForWriting.write(contentsOf: input)
                try stdin.fileHandleForWriting.close()
                let output = stdout.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                return (process.terminationStatus, output)
            }.value
        } onCancel: {
            process.terminate()
        }
    }
}

/// `brain meet calls`: one pass over the calls the iPhone recorded. It prints a count and never a name or a word of a call.
func runCalls(environment: [String: String], engines: Transcriber) async -> Int32 {
    // A people command that exits before it reads must not take brain-meet down with it.
    signal(SIGPIPE, SIG_IGN)
    guard let notes = environment["BRAIN_NOTES"], let held = environment["BRAIN_HELD"], let work = environment["BRAIN_WORK"],
        let me = environment["BRAIN_ME"], let brain = environment["BRAIN_BIN"]
    else {
        print("run this as brain meet calls")
        return 1
    }
    guard readsNotesHeader(notesContainer) else {
        print(Permission.fullDiskAccess.missing(holder: Holder.current.name))
        return 1
    }
    let workFolder = URL(fileURLWithPath: work)
    let version = "\(executableBuild())-\(ProcessInfo.processInfo.operatingSystemVersionString)"
    let pass = CallsPass(
        source: NoteStoreReader(container: notesContainer, work: workFolder), splitter: AVTrackSplitter(), transcriber: engines,
        people: brainPeople(URL(fileURLWithPath: brain)), work: workFolder, readable: URL(fileURLWithPath: notes),
        held: URL(fileURLWithPath: held), aiEnabled: environment["BRAIN_AI"] == "1", me: me, version: version)
    do {
        let changed = try await pass.run(retryBroken: true)
        var written = 0, waiting = 0
        for state in changed.values {
            switch state {
            case .written: written += 1
            case .waiting: waiting += 1
            case .unreadable(let reason): print("a call could not be read: \(reason)")
            default: break
            }
        }
        print("calls: \(written) written, \(waiting) waiting")
    } catch {
        print("brain meet calls: \(error.localizedDescription)")
        return 1
    }
    if let broken = callsBroken(work: workFolder) {
        print(broken.message)
    } else if let trouble = callsTrouble(work: workFolder) {
        print("brain could not read Notes this time: \(trouble). It will try again.")
    }
    return 0
}
