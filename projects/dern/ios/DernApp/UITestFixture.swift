import DernKit
import Foundation
import Observation
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

#if DEBUG && canImport(UIKit)
/// A Debug-only fixture for XCUITests, enabled by the `-DernUITestFixture`
/// launch argument. The app starts unlocked over a fake vault holding fixed
/// items, with no account and no PDS, so a UI test drives the real
/// `ItemDetailView`, privacy shield, lock screen and multi-window lock.
/// Copies go to `RecordingPasteboard` instead of the system pasteboard.
/// None of this is compiled into Release builds.
enum UITestFixture {
    static let launchArgument = "-DernUITestFixture"

    static var isEnabled: Bool {
        ProcessInfo.processInfo.arguments.contains(launchArgument)
    }

    static let pasteboard = RecordingPasteboard()

    /// Called once, from `DernIOSApp.init`, before any scene exists.
    @MainActor
    static func install(on model: DernAppModel) {
        AppClipboard.manager = ClipboardManager(writer: pasteboard)
        model.screen = .unlocked
    }

    static let vault = VaultSummary(
        reference: "uitest-vault",
        name: "UI Test Vault",
        owner: "did:plc:uitest",
        itemCount: 2,
        warnings: [],
        role: "reader"
    )

    static let creditCard = item(
        id: "uitest-card",
        name: "Test Card",
        kind: "#CreditCard",
        fields: [
            ("holder", "Ada Lovelace"),
            ("number", "4111111111111111"),
            ("cvc", "123"),
        ]
    )

    static let login = item(
        id: "uitest-login",
        name: "Test Login",
        kind: "#Login",
        fields: [
            ("username", "ada"),
            ("password", "correct-horse-battery-staple"),
        ]
    )

    private static func item(id: String, name: String, kind: String, fields: [(String, String)]) -> ItemDetail {
        ItemDetail(
            itemId: id,
            name: name,
            kind: kind,
            vault: vault.reference,
            version: 1,
            fields: fields.map { ItemField(key: $0.0, value: $0.1, derived: false) },
            notes: nil,
            needsRotation: false,
            tags: [],
            favorite: false,
            archived: false,
            trashed: false,
            urls: [],
            sections: [],
            attachments: [],
            createdAt: 0,
            updatedAt: 0,
            deletedAt: nil
        )
    }
}

/// Records what the app puts on the pasteboard. The UI test reads only
/// `summary`, never a copied value.
@Observable
final class RecordingPasteboard: PasteboardWriting, @unchecked Sendable {
    private(set) var current: String?
    private(set) var copies = 0
    private(set) var lastWasLocalOnly = false
    private(set) var lastHadExpiry = false

    func setPlainText(_ value: String, localOnly: Bool, expirationDate: Date?) {
        current = value
        copies += 1
        lastWasLocalOnly = localOnly
        lastHadExpiry = expirationDate != nil
    }

    func currentPlainText() -> String? {
        current
    }

    func clear() {
        current = nil
    }

    var summary: String {
        "copies=\(copies) localOnly=\(lastWasLocalOnly) expiry=\(lastHadExpiry) cleared=\(current == nil)"
    }
}

/// The fixture's root: the fake vault while unlocked, and the app's own
/// `RootView` (the lock screen) once locked.
struct UITestFixtureRoot: View {
    @Bindable var model: DernAppModel

    var body: some View {
        Group {
            if model.screen == .unlocked {
                NavigationStack {
                    List {
                        NavigationLink("Test Card") {
                            ItemDetailView(model: model, vault: UITestFixture.vault, detail: UITestFixture.creditCard)
                        }
                        NavigationLink("Test Login") {
                            ItemDetailView(model: model, vault: UITestFixture.vault, detail: UITestFixture.login)
                        }
                        Button("Lock Now") {
                            model.lockNow()
                        }
                        Button("Open Another Window") {
                            UIApplication.shared.requestSceneSessionActivation(
                                nil,
                                userActivity: nil,
                                options: nil,
                                errorHandler: nil
                            )
                        }
                    }
                    .navigationTitle(UITestFixture.vault.name)
                }
            } else {
                RootView(model: model)
            }
        }
        .safeAreaInset(edge: .bottom) {
            Text(UITestFixture.pasteboard.summary)
                .font(.caption2)
                .accessibilityIdentifier("dern.uitest.clipboard")
        }
    }
}
#endif
