// swift-tools-version: 6.2
import PackageDescription

// brain-meet: records a call on this Mac and writes a transcript. brain runs it as `brain meet`.
let package = Package(
    name: "brain-meet",
    platforms: [.macOS("26.0")],
    targets: [
        .target(name: "MeetCore"),
        // Everything that touches a microphone, a tap or a model lives here, where no test can build it.
        .executableTarget(
            name: "brain-meet",
            dependencies: ["MeetCore"],
            // macOS reads the purpose strings from the binary itself.
            linkerSettings: [.unsafeFlags(["-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist", "-Xlinker", "Info.plist"])]
        ),
        .testTarget(name: "MeetCoreTests", dependencies: ["MeetCore"]),
    ]
)
