// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Afterquill",
    platforms: [
        .macOS(.v13)
    ],
    products: [
        .executable(name: "Afterquill", targets: ["Afterquill"])
    ],
    targets: [
        .systemLibrary(
            name: "HewnFFI",
            path: "Sources/HewnFFI"
        ),
        .target(
            name: "HewnAudioShim",
            path: "Sources/HewnAudioShim",
            publicHeadersPath: "include"
        ),
        .executableTarget(
            name: "Afterquill",
            dependencies: ["HewnFFI", "HewnAudioShim"],
            path: "Sources/HewnApp",
            linkerSettings: [
                .unsafeFlags([
                    "-L", "../../target/release",
                    "-lhewn_ffi"
                ]),
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("ApplicationServices"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                .linkedFramework("UniformTypeIdentifiers"),
                .linkedLibrary("iconv")
            ]
        )
    ]
)
