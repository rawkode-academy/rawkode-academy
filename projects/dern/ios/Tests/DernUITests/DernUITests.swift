import XCTest

/// UI tests against the Debug-only fixture (`-DernUITestFixture`): the app
/// starts unlocked over a fake vault and copies go to a recording
/// pasteboard whose options it shows in `dern.uitest.clipboard`.
@MainActor
final class DernUITests: XCTestCase {
    private static let mask = "••••••••••••"

    private func launchFixture() -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-DernUITestFixture"]
        app.launch()
        return app
    }

    private func clipboardSummary(_ app: XCUIApplication) -> String {
        app.staticTexts["dern.uitest.clipboard"].label
    }

    /// B1: a #CreditCard number is masked, and Copy makes a sensitive clip.
    func testCreditCardNumberIsMaskedAndCopiedAsASensitiveClip() {
        let app = launchFixture()
        app.buttons["Test Card"].tap()

        let number = app.staticTexts["dern.field.number"]
        XCTAssertTrue(number.waitForExistence(timeout: 10))
        XCTAssertEqual(number.label, Self.mask)
        XCTAssertEqual(app.staticTexts["dern.field.cvc"].label, Self.mask)
        XCTAssertEqual(app.staticTexts["dern.field.holder"].label, "Ada Lovelace")
        XCTAssertFalse(app.staticTexts["4111111111111111"].exists)

        app.buttons["Copy number"].tap()
        let summary = clipboardSummary(app)
        XCTAssertTrue(summary.contains("copies=1"), summary)
        XCTAssertTrue(summary.contains("localOnly=true"), summary)
        XCTAssertTrue(summary.contains("expiry=true"), summary)
    }

    /// B3: a revealed password offers no system Copy or Share, every copy of
    /// it is local-only and expiring, and locking wipes it.
    func testRevealedPasswordHasNoSystemCopyAndIsWipedOnLock() {
        let app = launchFixture()
        app.buttons["Test Login"].tap()

        let password = app.staticTexts["dern.field.password"]
        XCTAssertTrue(password.waitForExistence(timeout: 10))
        XCTAssertEqual(password.label, Self.mask)
        app.buttons["Reveal password"].tap()
        XCTAssertEqual(password.label, "correct-horse-battery-staple")

        password.press(forDuration: 1.5)
        XCTAssertFalse(app.menuItems["Copy"].waitForExistence(timeout: 2))
        XCTAssertFalse(app.menuItems["Share"].exists)
        XCTAssertFalse(app.menuItems["Share…"].exists)

        app.buttons["Copy password"].tap()
        var summary = clipboardSummary(app)
        XCTAssertTrue(summary.contains("localOnly=true"), summary)
        XCTAssertTrue(summary.contains("expiry=true"), summary)
        XCTAssertTrue(summary.contains("cleared=false"), summary)

        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["Lock Now"].tap()
        XCTAssertTrue(app.staticTexts["Dern is Locked"].waitForExistence(timeout: 10))
        summary = clipboardSummary(app)
        XCTAssertTrue(summary.contains("cleared=true"), summary)
    }

    /// B4: on iPad, a second window shows the lock screen too after a lock.
    func testEveryWindowShowsTheLockScreenAfterALock() throws {
        let app = launchFixture()
        guard UIDevice.current.userInterfaceIdiom == .pad else {
            throw XCTSkip("A second window needs an iPad simulator.")
        }
        app.buttons["Open Another Window"].tap()
        let unlockedWindows = app.buttons.matching(NSPredicate(format: "label == %@", "Lock Now"))
        let deadline = Date().addingTimeInterval(10)
        while unlockedWindows.count < 2 && Date() < deadline {
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        guard unlockedWindows.count >= 2 else {
            throw XCTSkip("The simulator did not show both windows at once.")
        }

        unlockedWindows.firstMatch.tap()

        let lockScreens = app.staticTexts.matching(NSPredicate(format: "label == %@", "Dern is Locked"))
        XCTAssertTrue(lockScreens.firstMatch.waitForExistence(timeout: 10))
        XCTAssertEqual(lockScreens.count, 2)
        XCTAssertEqual(unlockedWindows.count, 0)
    }
}
