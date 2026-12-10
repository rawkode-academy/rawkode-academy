import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Covers the window with a privacy blur immediately on `willResignActiveNotification`
/// (preventing iOS App Switcher snapshots from capturing visible secrets) and
/// drives background/idle auto-lock plus `protectedDataWillBecomeUnavailable` locking.
public struct PrivacyShieldModifier: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    let isUnlocked: Bool
    let onAppBackgrounded: () -> Void
    let onCheckAutoLock: () -> Void
    let onImmediateLock: () -> Void

    @State private var obscured = false

    public init(
        isUnlocked: Bool,
        onAppBackgrounded: @escaping () -> Void,
        onCheckAutoLock: @escaping () -> Void,
        onImmediateLock: @escaping () -> Void
    ) {
        self.isUnlocked = isUnlocked
        self.onAppBackgrounded = onAppBackgrounded
        self.onCheckAutoLock = onCheckAutoLock
        self.onImmediateLock = onImmediateLock
    }

    public func body(content: Content) -> some View {
        ZStack {
            content
                .blur(radius: obscured && isUnlocked ? 18 : 0)
                .disabled(obscured && isUnlocked)

            if obscured && isUnlocked {
                Rectangle()
                    .fill(.ultraThinMaterial)
                    .ignoresSafeArea()
                    .overlay {
                        VStack(spacing: 12) {
                            Image(systemName: "lock.shield.fill")
                                .font(.system(size: 48))
                                .foregroundStyle(.tint)
                            Text("Dern Protected")
                                .font(.headline)
                        }
                    }
                    .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.15), value: obscured)
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            obscured = true
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
            obscured = false
            onCheckAutoLock()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataWillBecomeUnavailableNotification)) { _ in
            onImmediateLock()
        }
        #endif
        .onChange(of: scenePhase) { _, phase in
            switch phase {
            case .inactive:
                obscured = true
            case .background:
                obscured = true
                onAppBackgrounded()
            case .active:
                obscured = false
                onCheckAutoLock()
            @unknown default:
                break
            }
        }
    }
}

public extension View {
    func dernPrivacyShield(
        isUnlocked: Bool,
        onAppBackgrounded: @escaping () -> Void,
        onCheckAutoLock: @escaping () -> Void,
        onImmediateLock: @escaping () -> Void
    ) -> some View {
        modifier(
            PrivacyShieldModifier(
                isUnlocked: isUnlocked,
                onAppBackgrounded: onAppBackgrounded,
                onCheckAutoLock: onCheckAutoLock,
                onImmediateLock: onImmediateLock
            )
        )
    }
}
