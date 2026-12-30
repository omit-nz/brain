import Foundation
import MeetCore

/// The person's terminal. While recording, Enter, `d` then Enter, Ctrl-C and a closed window are
/// keys; afterwards the signals end the process again.
final class SystemTerminal: Terminal, @unchecked Sendable {
    private let lock = NSLock()
    private var sources: [DispatchSourceSignal] = []
    private var continuation: AsyncStream<Key>.Continuation?
    private var row = StatusRow(terminalProgram: ProcessInfo.processInfo.environment["TERM_PROGRAM"])
    private static let signals = [SIGINT, SIGHUP, SIGTERM]

    var interactive: Bool { isatty(STDIN_FILENO) == 1 }

    func say(_ line: String) {
        clearStatus()
        print(line)
        fflush(stdout)
    }

    func ask(_ prompt: String) -> String? {
        clearStatus()
        print(prompt, terminator: "")
        fflush(stdout)
        return readLine()
    }

    func status(_ line: String) {
        let text = lock.withLock { row.show(line, width: Self.width()) }
        print(text, terminator: "")
        fflush(stdout)
    }

    private func clearStatus() {
        let text = lock.withLock { row.end(width: Self.width()) }
        print(text, terminator: "")
    }

    /// The window's columns, nil when the output is not a window.
    private static func width() -> Int? {
        var size = winsize()
        guard ioctl(STDOUT_FILENO, TIOCGWINSZ, &size) == 0, size.ws_col > 0 else { return nil }
        return Int(size.ws_col)
    }

    func keys() -> AsyncStream<Key> {
        let (stream, continuation) = AsyncStream<Key>.makeStream()
        // A closed window must not kill the process on its next write.
        signal(SIGPIPE, SIG_IGN)
        let sources = Self.signals.map { number in
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .global())
            source.setEventHandler { continuation.yield(.keep) }
            source.resume()
            return source
        }
        lock.withLock {
            self.sources = sources
            self.continuation = continuation
        }
        Thread.detachNewThread {
            while let line = readLine() {
                switch line.trimmingCharacters(in: .whitespaces).lowercased() {
                case "": continuation.yield(.stop); return
                case "d": continuation.yield(.discard); return
                default: continue
                }
            }
            // The window closed.
            continuation.yield(.keep)
        }
        return stream
    }

    func stopListening() {
        let (sources, continuation) = lock.withLock {
            defer {
                self.sources = []
                self.continuation = nil
            }
            return (self.sources, self.continuation)
        }
        sources.forEach { $0.cancel() }
        Self.signals.forEach { signal($0, SIG_DFL) }
        continuation?.finish()
    }
}
