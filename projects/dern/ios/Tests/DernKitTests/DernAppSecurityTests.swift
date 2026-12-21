// Tests of the Dern app target itself. DernKitTests is hosted by Dern.app
// (TEST_HOST), so it can import the app module; SwiftPM builds of
// DernSupport have no app module and skip this file.
#if canImport(UIKit) && canImport(Dern)
@testable import Dern
import UIKit
import XCTest

/// B4: the delegate installed with `@UIApplicationDelegateAdaptor` refuses
/// third-party keyboards and nothing else.
@MainActor
final class DernAppDelegateTests: XCTestCase {
    func testRefusesThirdPartyKeyboards() {
        let delegate = DernAppDelegate()
        XCTAssertFalse(delegate.application(UIApplication.shared, shouldAllowExtensionPointIdentifier: .keyboard))
    }

    func testAllowsOtherExtensionPoints() {
        let delegate = DernAppDelegate()
        let share = UIApplication.ExtensionPointIdentifier(rawValue: "com.apple.share-services")
        XCTAssertTrue(delegate.application(UIApplication.shared, shouldAllowExtensionPointIdentifier: share))
    }

    func testRunningAppRefusesThirdPartyKeyboards() {
        // Through the delegate UIKit actually asks: SwiftUI's own delegate
        // must forward the question to DernAppDelegate.
        let answer = UIApplication.shared.delegate?.application?(
            UIApplication.shared,
            shouldAllowExtensionPointIdentifier: .keyboard
        )
        XCTAssertEqual(answer, false)
    }
}

/// B4 / P0-4b: the privacy cover is a window above the scene's other
/// windows, so it also hides sheets, full-screen covers and alerts, and it
/// is raised synchronously when the scene deactivates.
@MainActor
final class SceneShieldTests: XCTestCase {
    private var probe: SceneShieldProbe.ProbeView?

    // XCTest runs the async tearDown on the main actor.
    override func tearDown() async throws {
        probe?.removeCoverWindow()
        probe?.removeFromSuperview()
        probe = nil
        try await super.tearDown()
    }

    private func attachProbe() throws -> (SceneShieldProbe.ProbeView, UIWindowScene, UIWindow) {
        let scene = try XCTUnwrap(
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first,
            "the host app has no window scene"
        )
        let window = try XCTUnwrap(scene.windows.first(where: { $0.isKeyWindow }) ?? scene.windows.first)
        let view = SceneShieldProbe.ProbeView(frame: .zero)
        window.addSubview(view)
        probe = view
        // Start from an active scene whatever state the host launched in.
        NotificationCenter.default.post(name: UIScene.didActivateNotification, object: scene)
        return (view, scene, window)
    }

    func testCoverWindowSitsAboveTheAppWindowAndItsSheets() throws {
        let (view, scene, window) = try attachProbe()
        // Present from the topmost controller (the app may already show one)
        // and wait for UIKit to finish putting the sheet in a window.
        var presenter = try XCTUnwrap(window.rootViewController)
        while let next = presenter.presentedViewController { presenter = next }
        let sheet = UIViewController()
        let presented = expectation(description: "sheet presented")
        presenter.present(sheet, animated: false) { presented.fulfill() }
        wait(for: [presented], timeout: 5)
        defer { sheet.dismiss(animated: false) }

        view.update(isUnlocked: true, covered: true, onCaptureChange: { _ in })

        let cover = try XCTUnwrap(view.coverWindow)
        XCTAssertFalse(cover.isHidden)
        XCTAssertTrue(cover.windowScene === scene)
        XCTAssertGreaterThan(cover.windowLevel.rawValue, UIWindow.Level.alert.rawValue)
        XCTAssertGreaterThan(cover.windowLevel.rawValue, window.windowLevel.rawValue)
        XCTAssertTrue(sheet.view.window === window, "the sheet is presented in the app window, under the cover")
        XCTAssertFalse(cover.isKeyWindow, "the cover never takes focus or the keyboard")

        view.update(isUnlocked: true, covered: false, onCaptureChange: { _ in })
        XCTAssertTrue(cover.isHidden)
    }

    func testDeactivationRaisesTheCoverBeforeSwiftUIUpdates() throws {
        let (view, scene, _) = try attachProbe()
        view.update(isUnlocked: true, covered: false, onCaptureChange: { _ in })
        XCTAssertTrue(view.coverWindow?.isHidden ?? true)

        NotificationCenter.default.post(name: UIScene.willDeactivateNotification, object: scene)
        XCTAssertEqual(view.coverWindow?.isHidden, false)

        // A late SwiftUI update that has not seen the deactivation yet must
        // not lower it.
        view.update(isUnlocked: true, covered: false, onCaptureChange: { _ in })
        XCTAssertEqual(view.coverWindow?.isHidden, false)

        NotificationCenter.default.post(name: UIScene.didActivateNotification, object: scene)
        XCTAssertEqual(view.coverWindow?.isHidden, true)
    }

    func testLockNowIncrementsLockGenerationAndDetectsPolicyLoosening() throws {
        let model = DernAppModel()
        let before = model.lockGeneration
        model.lockNow()
        XCTAssertEqual(model.lockGeneration, before &+ 1)

        // Default sessionPolicy is 300s idle and lockOnBackground = true.
        XCTAssertFalse(model.isLooseningAutoLockPolicy(timeoutSeconds: 60, lockOnBackground: true))
        XCTAssertFalse(model.isLooseningAutoLockPolicy(timeoutSeconds: 0, lockOnBackground: true))
        XCTAssertTrue(model.isLooseningAutoLockPolicy(timeoutSeconds: 900, lockOnBackground: true))
        XCTAssertTrue(model.isLooseningAutoLockPolicy(timeoutSeconds: 300, lockOnBackground: false))
    }

    func testLockedVaultIsNeverCovered() throws {
        let (view, scene, _) = try attachProbe()
        view.update(isUnlocked: false, covered: false, onCaptureChange: { _ in })
        NotificationCenter.default.post(name: UIScene.willDeactivateNotification, object: scene)
        XCTAssertTrue(view.coverWindow?.isHidden ?? true)
        NotificationCenter.default.post(name: UIScene.didActivateNotification, object: scene)
    }
}
#endif
