// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "dellctl",
    platforms: [.macOS(.v13)],
    products: [.executable(name: "dellctl", targets: ["dellctl"])],
    targets: [
        .target(name: "DDCBridge", linkerSettings: [.linkedFramework("IOKit"), .linkedFramework("CoreFoundation")]),
        .target(name: "DellCore", dependencies: ["DDCBridge"]),
        .executableTarget(name: "dellctl", dependencies: ["DellCore"], linkerSettings: [.linkedFramework("Carbon")]),
        .testTarget(name: "DellCoreTests", dependencies: ["DellCore"], path: "tests/DellCoreTests")
    ]
)
