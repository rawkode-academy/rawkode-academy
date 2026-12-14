import DernKit
import SwiftUI

@main
struct DernIOSApp: App {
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
