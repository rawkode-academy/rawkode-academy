#if canImport(DernKit)
@testable import DernKit
#else
@testable import DernSupport
#endif
#if canImport(UIKit)
import UIKit
#endif
import XCTest

final class ExtensionPointPolicyTests: XCTestCase {
    func testRefusesThirdPartyKeyboardsOnly() {
        XCTAssertFalse(ExtensionPointPolicy.allows(extensionPointIdentifier: "com.apple.keyboard-service"))
        XCTAssertTrue(ExtensionPointPolicy.allows(extensionPointIdentifier: "com.apple.share-services"))
        XCTAssertTrue(ExtensionPointPolicy.allows(extensionPointIdentifier: "com.apple.widgetkit-extension"))
    }

    #if canImport(UIKit)
    func testKeyboardIdentifierMatchesUIKit() {
        XCTAssertEqual(UIApplication.ExtensionPointIdentifier.keyboard.rawValue, ExtensionPointPolicy.keyboardIdentifier)
        XCTAssertFalse(
            ExtensionPointPolicy.allows(extensionPointIdentifier: UIApplication.ExtensionPointIdentifier.keyboard.rawValue)
        )
    }
    #endif
}

final class PrivacyShieldStateTests: XCTestCase {
    func testScreenCaptureCoversAnUnlockedVaultWithoutLocking() {
        var shield = PrivacyShieldState()
        XCTAssertFalse(shield.coversContent(isUnlocked: true))

        shield.screenIsCaptured = true
        XCTAssertTrue(shield.coversContent(isUnlocked: true))
        // The state carries no lock: the caller's unlocked session is untouched.
        XCTAssertTrue(shield.sceneIsActive)

        shield.screenIsCaptured = false
        XCTAssertFalse(shield.coversContent(isUnlocked: true))
    }

    func testInactiveSceneIsCovered() {
        var shield = PrivacyShieldState()
        shield.sceneIsActive = false
        XCTAssertTrue(shield.coversContent(isUnlocked: true))
        shield.screenIsCaptured = true
        shield.sceneIsActive = true
        XCTAssertTrue(shield.coversContent(isUnlocked: true))
    }

    func testLockedVaultNeedsNoCover() {
        let shield = PrivacyShieldState(sceneIsActive: false, screenIsCaptured: true)
        XCTAssertFalse(shield.coversContent(isUnlocked: false))
    }
}
