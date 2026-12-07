import Foundation
import MeetCore

/// A system sound from another program, since the tap leaves this one out.
private func playSound() async throws {
    let player = Process()
    player.executableURL = URL(fileURLWithPath: "/usr/bin/afplay")
    player.arguments = ["/System/Library/Sounds/Glass.aiff"]
    try player.run()
    player.waitUntilExit()
}

/// Everything a call needs fetched, ahead of it.
@Sendable private func fetch() async throws {
    print("Fetching what transcription needs, once.")
    for locale in ["en_NZ", "en_US"] {
        try await AppleTranscriber().prepare(Locale(identifier: locale))
    }
    try await FluidDiariser().prepare()
}

/// Seconds that pass, sleep included, on a clock nothing sets.
private func steadySeconds() -> @Sendable () -> TimeInterval {
    let began = ContinuousClock.now
    return { (ContinuousClock.now - began) / .seconds(1) }
}

private func stayAwake() -> NSObjectProtocol {
    ProcessInfo.processInfo.beginActivity(options: [.userInitiated, .idleSystemSleepDisabled], reason: "recording a call")
}

/// Keeps the Mac from sleeping while a watch is recording, and only then.
private final class Awake: Capture, @unchecked Sendable {
    private let capture: Capture
    private var activity: NSObjectProtocol?

    init(_ capture: Capture) { self.capture = capture }

    func start(you: URL, them: URL, events: @escaping @Sendable (CaptureEvent) -> Void) async throws -> TimeInterval {
        activity = stayAwake()
        return try await capture.start(you: you, them: them, events: events)
    }

    /// Called after a start that failed, too.
    func stop() async {
        await capture.stop()
        if let activity { ProcessInfo.processInfo.endActivity(activity) }
        activity = nil
    }
}

/// The consent source config names, or nil when it names none. One that is named and cannot be used
/// stops the run.
private func consent(_ env: Env) -> ConsentClient? {
    do {
        return try configuredSource(env, transport: urlSessionTransport)
    } catch {
        print("brain meet could not start: \(error.localizedDescription)")
        exit(1)
    }
}

let engines = Engines(transcriber: AppleTranscriber(), diariser: FluidDiariser())
let terminal = SystemTerminal()
let arguments = Array(CommandLine.arguments.dropFirst())

// `settle` is brain's, run when no watch may start again. It needs only the folder of the work.
if arguments == ["settle"], let work = ProcessInfo.processInfo.environment["BRAIN_WORK"] {
    exit(await settleLeft(in: URL(fileURLWithPath: work), terminal: terminal))
}
if arguments == ["check"] {
    exit(await check(terminal: terminal, capture: MacCapture(), prepare: fetch, playSound: playSound))
}
// `watch --check` is brain's, asked before it has launchd run a watch.
guard [[], ["retry"], ["drop"], ["watch"], ["watch", "--check"]].contains(arguments) else {
    print("usage: brain meet [--no-ai | check | retry | drop | watch [--install]]")
    exit(2)
}
guard let env = Env.from(ProcessInfo.processInfo.environment) else {
    print("run this as brain meet")
    exit(1)
}
switch arguments.first {
case "retry":
    exit(await retry(env: env, terminal: terminal, finisher: engines))
case "drop":
    exit(await drop(env: env, terminal: terminal))
case "watch":
    guard let source = consent(env) else {
        print("brain meet watch could not start: \(SourceError.unset.localizedDescription)")
        exit(1)
    }
    if arguments.last == "--check" { exit(0) }
    exit(
        await watch(
            env: env, terminal: terminal, capture: Awake(MacCapture()), finisher: engines, source: source,
            people: BrainPeople(env, terminal: terminal, spawn: spawnProgram), now: { Date() }, steady: steadySeconds()))
default:
    let activity = stayAwake()
    let code = await record(env: env, terminal: terminal, capture: MacCapture(), finisher: engines, source: consent(env), people: BrainPeople(env, terminal: terminal, spawn: spawnProgram), now: { Date() }, steady: steadySeconds())
    ProcessInfo.processInfo.endActivity(activity)
    exit(code)
}
