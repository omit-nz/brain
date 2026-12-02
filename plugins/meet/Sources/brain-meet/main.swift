import Foundation
import AppKit
import AVFoundation
import MeetCore

/// A system sound from another program, since the tap leaves this one out.
func playSound() async throws {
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

/// Microphone status and the system audio test, as brain meet asks them before a call.
let permissions = Permissions(
    micStatus: {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .notDetermined: .notDetermined
        case .authorized: .authorized
        default: .denied
        }
    },
    requestMicrophone: { await AVCaptureDevice.requestAccess(for: .audio) ? .authorized : .denied },
    testSystemAudio: { await testSystemAudio(capture: MacCapture(), outputAudible: outputIsAudible, playSound: playSound) },
    openPane: { NSWorkspace.shared.open($0.pane) },
    holder: Holder.current.name,
    build: "\(Holder.current.name)-\(executableBuild())")

let engines = Engines(transcriber: AppleTranscriber(), diariser: FluidDiariser())
let terminal = SystemTerminal()
let arguments = Array(CommandLine.arguments.dropFirst())

if arguments == ["permissions"] {
    runPermissionsPanel()
}
if arguments == ["permissions", "calls"] {
    runPermissionsPanel(Permission.callNotes)
}
if arguments == ["calls"] {
    exit(await runCalls(environment: ProcessInfo.processInfo.environment, engines: AppleTranscriber()))
}
if arguments == ["check"] {
    exit(await check(terminal: terminal, capture: MacCapture(), holder: Holder.current.name, outputAudible: outputIsAudible, prepare: fetch, playSound: playSound))
}
guard arguments.count <= 1, [nil, "retry", "drop"].contains(arguments.first) else {
    print("usage: brain meet [--no-ai | check | permissions [calls] | calls | retry | drop]")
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
    let code = await record(env: env, terminal: terminal, capture: MacCapture(), finisher: engines, permissions: permissions, now: { Date() })
    ProcessInfo.processInfo.endActivity(activity)
    exit(code)
}

/// The recorder's size and modification time: a rebuilt or replaced binary is a new build.
func executableBuild() -> String {
    let attributes = try? FileManager.default.attributesOfItem(atPath: CommandLine.arguments[0])
    let size = (attributes?[.size] as? Int) ?? 0
    let modified = (attributes?[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
    return "\(size)-\(Int(modified))"
}
