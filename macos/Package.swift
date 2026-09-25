// swift-tools-version:6.2
import PackageDescription

let package = Package(
    name: "RushDinoMac",
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "RushDino", targets: ["RushDinoMac"]),
        // Linked by the Xcode app target (RushDino.xcodeproj).
        .library(name: "RushDinoCore", targets: ["RushDinoCore"]),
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
