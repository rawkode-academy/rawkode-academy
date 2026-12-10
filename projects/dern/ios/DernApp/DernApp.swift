import DernKit
import SwiftUI

@main
struct DernIOSApp: App {
    @State private var model = DernAppModel()

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                .dernPrivacyShield(
                    isUnlocked: model.screen == .unlocked,
                    onAppBackgrounded: { model.onAppBackgrounded() },
                    onCheckAutoLock: { model.checkAutoLockDeadline() },
                    onImmediateLock: { model.lockNow() }
                )
                .task {
                    await model.bootstrap()
                }
        }
    }
}
