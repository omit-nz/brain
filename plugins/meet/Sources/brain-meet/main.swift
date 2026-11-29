import Foundation

switch CommandLine.arguments.dropFirst().first {
case "check":
    exit(await runCheck())
default:
    print("usage: brain-meet check")
    exit(2)
}
