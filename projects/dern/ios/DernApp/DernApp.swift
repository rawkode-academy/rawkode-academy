import DernKit
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

@main
struct DernIOSApp: App {
    #if canImport(UIKit)
    @UIApplicationDelegateAdaptor(DernAppDelegate.self) private var appDelegate
    #endif
    @State private var model: DernAppModel

    init() {
        let model = DernAppModel()
        #if DEBUG && canImport(UIKit)
        if UITestFixture.isEnabled {
            UITestFixture.install(on: model)
        }
        #endif
        _model = State(initialValue: model)
    }

    var body: some Scene {
        WindowGroup {
            sceneRoot
                // Touches anywhere in the window, sheets included, and typing
                // count as activity for the idle auto-lock.
                .dernUserActivity { model.recordUserActivity() }
                .dernPrivacyShield(
                    isUnlocked: model.screen == .unlocked,
                    onAppBackgrounded: { model.onAppBackgrounded() },
                    onCheckAutoLock: { model.checkAutoLockDeadline() },
                    onImmediateLock: { model.lockNow() }
                )
        }
    }

    @ViewBuilder
    private var sceneRoot: some View {
        #if DEBUG && canImport(UIKit)
        if UITestFixture.isEnabled {
            UITestFixtureRoot(model: model)
        } else {
            appRoot
        }
        #else
        appRoot
        #endif
    }

    private var appRoot: some View {
        RootView(model: model)
            .task {
                await model.bootstrap()
            }
            .task {
                await model.runForegroundIdleLock()
            }
    }
}

#if canImport(UIKit)
/// Refuses third-party keyboards everywhere in the app, so revealed secrets,
/// open-field values, notes and manual ticket entry are only ever typed on the
/// system keyboard (`ExtensionPointPolicy`).
@MainActor
final class DernAppDelegate: NSObject, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        shouldAllowExtensionPointIdentifier extensionPointIdentifier: UIApplication.ExtensionPointIdentifier
    ) -> Bool {
        if extensionPointIdentifier == .keyboard {
            return false
        }
        return ExtensionPointPolicy.allows(extensionPointIdentifier: extensionPointIdentifier.rawValue)
    }
}
#endif
