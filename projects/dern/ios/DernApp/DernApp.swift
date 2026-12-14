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
    @State private var model = DernAppModel()

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                // Touches anywhere in the window, sheets included, and typing
                // count as activity for the idle auto-lock.
                .dernUserActivity { model.recordUserActivity() }
                .dernPrivacyShield(
                    isUnlocked: model.screen == .unlocked,
                    onAppBackgrounded: { model.onAppBackgrounded() },
                    onCheckAutoLock: { model.checkAutoLockDeadline() },
                    onImmediateLock: { model.lockNow() }
                )
                .task {
                    await model.bootstrap()
                }
                .task {
                    await model.runForegroundIdleLock()
                }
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
