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

let engines = Engines(transcriber: AppleTranscriber(), diariser: FluidDiariser())
let terminal = SystemTerminal()
let arguments = Array(CommandLine.arguments.dropFirst())

guard let mode = Mode(arguments: arguments) else {
    print("usage: brain meet [--no-ai | check | retry | drop]")
    exit(2)
}
if mode == .check {
    exit(await check(terminal: terminal, capture: MacCapture(), prepare: fetch, playSound: playSound))
}
// brain's daemon runs this one for a voice note, with none of a call's environment.
if case .transcribe(let locale) = mode {
    // brain kills a run after 300 s, but one that has since ended cannot, and a hung engine would
    // stay with the audio in memory. `_exit` waits on nothing the engine holds.
    deadline(.seconds(330)) { _exit(1) }
    let heard = await transcribe(FileHandle.standardInput.readDataToEndOfFile()) { samples in
        try await AppleTranscriber().words(samples, locale: Locale(identifier: locale))
    }
    print(heard.said, terminator: "")
    exit(heard.code)
}
guard let env = Env.from(ProcessInfo.processInfo.environment) else {
    print("run this as brain meet")
    exit(1)
}
switch mode {
case .retry:
    exit(await retry(env: env, terminal: terminal, finisher: engines))
case .drop:
    exit(await drop(env: env, terminal: terminal))
default:
    let activity = ProcessInfo.processInfo.beginActivity(options: [.userInitiated, .idleSystemSleepDisabled], reason: "recording a call")
    let code = await record(env: env, terminal: terminal, capture: MacCapture(), finisher: engines, now: { Date() })
    ProcessInfo.processInfo.endActivity(activity)
    exit(code)
}
