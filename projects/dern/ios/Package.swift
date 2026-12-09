// swift-tools-version: 6.0
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let xcframeworkURL = packageDir.appendingPathComponent("DernMobileFFI.xcframework")
let hasXCFramework = FileManager.default.fileExists(atPath: xcframeworkURL.path)

var products: [Product] = [
    .library(name: "DernSupport", targets: ["DernSupport"]),
]

var targets: [Target] = [
    .target(
        name: "DernSupport",
        path: "DernKit",
        sources: [
            "Security",
            "Auth/QRScannerSheet.swift",
            "Autofill/CredentialIdentitySync.swift",
            "Shims/DernBindingsBridge.swift",
        ],
        swiftSettings: [
            .swiftLanguageMode(.v6),
        ]
    ),
    .testTarget(
        name: "DernKitTests",
        dependencies: ["DernSupport"],
        path: "Tests/DernKitTests",
        swiftSettings: [
            .swiftLanguageMode(.v6),
        ]
    ),
]

if hasXCFramework {
    products.append(.library(name: "DernKit", targets: ["DernKit"]))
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
            swiftSettings: [
                .swiftLanguageMode(.v6),
            ],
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
}

let package = Package(
    name: "Dern",
    platforms: [
        .iOS(.v17),
    ],
    products: products,
    targets: targets
)
