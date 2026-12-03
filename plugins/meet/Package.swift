// swift-tools-version: 6.2
import PackageDescription

// brain-meet: records a call on this Mac and writes a transcript. brain runs it as `brain meet`.
let package = Package(
    name: "brain-meet",
    platforms: [.macOS("26.0")],
    dependencies: [
        // Speaker splitting only (Apache-2.0), pinned as the omit iPhone app pins it. Without the other
        // traits no prebuilt text engine is linked.
        .package(url: "https://github.com/FluidInference/FluidAudio", exact: "0.18.2", traits: ["Diarizer"])
    ],
    targets: [
        .target(name: "MeetCore"),
        // Everything that touches a microphone, a tap or a model lives here, where no test can drive it.
        .executableTarget(
            name: "brain-meet",
            dependencies: ["MeetCore", .product(name: "FluidAudio", package: "FluidAudio")],
            // macOS reads the purpose strings from the binary itself.
            linkerSettings: [.unsafeFlags(["-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist", "-Xlinker", "Info.plist"])]
        ),
        .testTarget(name: "MeetCoreTests", dependencies: ["MeetCore", "brain-meet"], exclude: ["Fixtures"]),
    ]
)
