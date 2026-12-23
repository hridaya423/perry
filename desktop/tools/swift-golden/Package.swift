// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "swift-golden",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(path: "../../../Packages/PerryCore"),
        .package(path: "../../../Packages/PerryRuntimes"),
        .package(path: "../../../Packages/PerryGuide"),
        .package(path: "../../../Packages/PerryBrain"),
    ],
    targets: [
        .executableTarget(
            name: "swift-golden",
            dependencies: [.product(name: "PerryCore", package: "PerryCore")],
            path: "Sources/swift-golden"
        ),
        .executableTarget(
            name: "swift-golden-runtimes",
            dependencies: [
                .product(name: "PerryCore", package: "PerryCore"),
                .product(name: "PerryRuntimes", package: "PerryRuntimes"),
            ],
            path: "Sources/swift-golden-runtimes"
        ),
        .executableTarget(
            name: "swift-golden-guide",
            dependencies: [
                .product(name: "PerryCore", package: "PerryCore"),
                .product(name: "PerryRuntimes", package: "PerryRuntimes"),
                .product(name: "PerryGuide", package: "PerryGuide"),
            ],
            path: "Sources/swift-golden-guide"
        ),
        .executableTarget(
            name: "swift-golden-brain",
            dependencies: [
                .product(name: "PerryCore", package: "PerryCore"),
                .product(name: "PerryBrain", package: "PerryBrain"),
            ],
            path: "Sources/swift-golden-brain"
        ),
    ]
)
