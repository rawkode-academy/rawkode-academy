import DernKit
import SwiftUI

@main
struct DernIOSApp: App {
    @State private var model = DernAppModel()

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                // Taps anywhere count as activity for the idle auto-lock,
                // without taking the gesture from the views underneath.
                .simultaneousGesture(TapGesture().onEnded { model.recordUserActivity() })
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
