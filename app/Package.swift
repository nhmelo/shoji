// swift-tools-version: 6.2

// The shoji macOS app. Every module and test lives in this package, so the app builds and
// tests with plain `swift build` / `swift test`; `cargo xtask build` assembles the bundle.
// What each module owns: docs/swift/modules-and-packages.md.

import PackageDescription

/// Settings for every target: Swift 6 (complete concurrency checking), Approachable
/// Concurrency, and warnings as errors. See docs/swift/tooling.md.
let engineSettings: [SwiftSetting] = [
    .enableUpcomingFeature("NonisolatedNonsendingByDefault"),
    .enableUpcomingFeature("InferIsolatedConformances"),
    .treatAllWarnings(as: .error),
]

/// Settings for the app and UI targets, which default to the main actor.
let uiSettings: [SwiftSetting] = engineSettings + [.defaultIsolation(MainActor.self)]

let package = Package(
    name: "Shoji",
    // Must match MACOSX_DEPLOYMENT_TARGET in .cargo/config.toml.
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "ShojiApp", targets: ["ShojiApp"])
    ],
    dependencies: [
        // The protocol's wire types are generated from its schema by this package's
        // protoc-gen-swift (run by `cargo xtask codegen`) and use its runtime library.
        .package(url: "https://github.com/apple/swift-protobuf.git", exact: "1.42.1")
    ],
    targets: [
        .target(
            name: "ShojiProtocol",
            dependencies: [.product(name: "SwiftProtobuf", package: "swift-protobuf")],
            swiftSettings: engineSettings
        ),
        .testTarget(
            name: "ShojiProtocolTests",
            dependencies: ["ShojiProtocol"],
            swiftSettings: engineSettings
        ),
        .target(
            name: "ShojiClient",
            dependencies: ["ShojiProtocol"],
            swiftSettings: engineSettings
        ),
        .target(
            name: "ShojiTestClocks",
            path: "Tests/ShojiTestClocks",
            swiftSettings: engineSettings
        ),
        .testTarget(
            name: "ShojiClientTests",
            dependencies: ["ShojiClient", "ShojiTestClocks"],
            swiftSettings: engineSettings
        ),
        .target(
            name: "WorkspaceModel",
            dependencies: ["ShojiClient", "ShojiProtocol", "TerminalRendering"],
            swiftSettings: engineSettings
        ),
        .testTarget(
            name: "WorkspaceModelTests",
            dependencies: ["WorkspaceModel", "ShojiTestClocks"],
            swiftSettings: engineSettings
        ),
        .executableTarget(
            name: "ShojiApp",
            dependencies: ["ShojiClient", "TerminalRendering", "WorkspaceModel", "WorkspaceUI"],
            swiftSettings: uiSettings
        ),
        .target(
            name: "TerminalRendering",
            // Compiled into default.metallib by `cargo xtask`, not by SwiftPM.
            exclude: ["Shaders"],
            swiftSettings: engineSettings
        ),
        .testTarget(
            name: "TerminalRenderingTests",
            dependencies: ["TerminalRendering"],
            // Read and recorded through #filePath; see RenderHarness.swift.
            exclude: ["References"],
            swiftSettings: engineSettings
        ),
        .target(
            name: "WorkspaceUI",
            dependencies: ["ShojiClient", "TerminalRendering", "WorkspaceModel"],
            swiftSettings: uiSettings
        ),
        .testTarget(
            name: "WorkspaceUITests",
            dependencies: ["ShojiClient", "ShojiProtocol", "WorkspaceModel", "WorkspaceUI"],
            swiftSettings: uiSettings
        ),
    ],
    swiftLanguageModes: [.v6]
)
