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

/// Until transcription is wired in, a call is kept for `retry`.
private struct NotBuilt: Finisher, LocalizedError {
    var errorDescription: String? { "this build cannot transcribe yet" }
    func finish(_ folder: URL, _ session: Session) async throws -> URL { throw self }
}

let terminal = SystemTerminal()
let arguments = Array(CommandLine.arguments.dropFirst())

if arguments == ["check"] {
    exit(await check(terminal: terminal, capture: MacCapture(), playSound: playSound))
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
    exit(await retry(env: env, terminal: terminal, finisher: NotBuilt()))
case "drop":
    exit(await drop(env: env, terminal: terminal))
default:
    let activity = ProcessInfo.processInfo.beginActivity(options: [.userInitiated, .idleSystemSleepDisabled], reason: "recording a call")
    let code = await record(env: env, terminal: terminal, capture: MacCapture(), finisher: NotBuilt(), now: { Date() })
    ProcessInfo.processInfo.endActivity(activity)
    exit(code)
}
