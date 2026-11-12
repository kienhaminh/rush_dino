// swift-tools-version:6.2
import PackageDescription

let package = Package(
    name: "RushDinoMac",
    platforms: [.macOS(.v26)],
    products: [
        // Bare executable for scripts/build-and-run.sh. Named apart from the
        // app scheme ("RushDino") so Xcode does not list two RushDino schemes.
        .executable(name: "RushDinoMac", targets: ["RushDinoMac"]),
        // Linked by the Xcode app target (RushDino.xcodeproj).
        .library(name: "RushDinoCore", targets: ["RushDinoCore"]),
    ],
    dependencies: [
        // Plays the teammates' Lottie avatars. The precompiled mirror upstream recommends.
        .package(url: "https://github.com/airbnb/lottie-spm.git", from: "4.6.1"),
    ],
    targets: [
        // Transport, auth, and data models: no UI, fully unit-testable.
        .target(name: "RushDinoCore"),
        // SwiftUI shell.
        .executableTarget(
            name: "RushDinoMac",
            dependencies: [
                "RushDinoCore",
                .product(name: "Lottie", package: "lottie-spm"),
            ],
            linkerSettings: [
                .unsafeFlags(["-Xlinker", "-interposable"], .when(configuration: .debug)),
            ]
        ),
        .testTarget(
            name: "RushDinoCoreTests",
            dependencies: ["RushDinoCore"],
            resources: [.copy("Fixtures")]
        ),
        .testTarget(
            name: "RushDinoMacTests",
            dependencies: ["RushDinoMac"]
        ),
    ],
    swiftLanguageModes: [.v5]
)
