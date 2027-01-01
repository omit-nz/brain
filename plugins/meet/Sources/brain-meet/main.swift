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

// Every run deletes sound past its seven days, as the words said after a call promise. A bare
// `brain meet` does it inside `record`.
if !arguments.isEmpty, let env = Env.from(ProcessInfo.processInfo.environment) {
    expire(in: env.work, now: Date(), terminal: terminal)
}
if arguments == ["check"] {
    exit(await check(terminal: terminal, capture: MacCapture(), prepare: fetch, playSound: playSound))
}
guard arguments.count <= 1, [nil, "retry", "drop"].contains(arguments.first) else {
    print("usage: brain meet [--no-ai | check | retry | drop]")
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
default:
    let activity = ProcessInfo.processInfo.beginActivity(options: [.userInitiated, .idleSystemSleepDisabled], reason: "recording a call")
    let code = await record(env: env, terminal: terminal, capture: MacCapture(), finisher: engines, now: { Date() })
    ProcessInfo.processInfo.endActivity(activity)
    exit(code)
}
