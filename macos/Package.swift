// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "RushDinoMac",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "RushDino", targets: ["RushDinoMac"]),
    ],
    targets: [
        // Transport, auth, and data models: no UI, fully unit-testable.
        .target(name: "RushDinoCore"),
        // SwiftUI shell.
        .executableTarget(name: "RushDinoMac", dependencies: ["RushDinoCore"]),
        .testTarget(name: "RushDinoCoreTests", dependencies: ["RushDinoCore"]),
    ],
    swiftLanguageModes: [.v5]
)
