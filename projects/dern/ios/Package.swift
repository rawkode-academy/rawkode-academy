// swift-tools-version: 6.0
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let xcframeworkURL = packageDir.appendingPathComponent("DernMobileFFI.xcframework")
let hasXCFramework = FileManager.default.fileExists(atPath: xcframeworkURL.path)

// With the FFI xcframework, DernKit compiles the DernKit sources against the
// generated bindings. Without it, DernSupport compiles the same sources with
// the FFI parts left out. SwiftPM refuses two targets that share sources, so
// only one of them is ever declared, and the tests build against that one.
let swiftSettings: [SwiftSetting] = [.swiftLanguageMode(.v6)]
let library = hasXCFramework ? "DernKit" : "DernSupport"

var products: [Product] = [
    .library(name: library, targets: [library]),
]

var targets: [Target] = [
    .testTarget(
        name: "DernKitTests",
        dependencies: [.target(name: library)],
        path: "Tests/DernKitTests",
        swiftSettings: swiftSettings
    ),
]

if hasXCFramework {
    targets.append(
        .binaryTarget(
            name: "dern_mobileFFI",
            path: "DernMobileFFI.xcframework"
        )
    )
    targets.append(
        .target(
            name: "DernKit",
            dependencies: ["dern_mobileFFI"],
            path: ".",
            exclude: [
                "DernApp",
                "DernCredentialProvider",
                "Tests",
                "Dern.xcodeproj",
                "Generated/dern_mobileFFI.h",
                "Generated/module.modulemap",
                "README.md",
                "project.yml",
            ],
            sources: [
                "Generated/dern_mobile.swift",
                "DernKit",
            ],
            swiftSettings: swiftSettings,
            linkerSettings: [
                .linkedLibrary("resolv"),
                .linkedFramework("Security"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("SystemConfiguration"),
                .linkedFramework("LocalAuthentication"),
                .linkedFramework("AuthenticationServices"),
            ]
        )
    )
} else {
    targets.append(
        .target(
            name: "DernSupport",
            path: "DernKit",
            sources: [
                "Security",
                "Auth/QRScannerSheet.swift",
                "Autofill/CredentialIdentitySync.swift",
                "Shims/DernBindingsBridge.swift",
            ],
            swiftSettings: swiftSettings
        )
    )
}

let package = Package(
    name: "Dern",
    // macOS only so `swift test` can build the package on the host; the
    // app itself ships on iOS.
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: products,
    targets: targets
)
