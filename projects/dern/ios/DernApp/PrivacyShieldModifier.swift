import SwiftUI
#if canImport(UIKit)
import UIKit
import UIKit.UIGestureRecognizerSubclass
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

#if canImport(UIKit)
/// Reports the start of every touch in its window without taking part in
/// gesture recognition: it fails at once, so taps, scrolls and drags reach
/// the views underneath unchanged.
private final class UserActivityRecognizer: UIGestureRecognizer {
    private let onActivity: @MainActor () -> Void

    init(onActivity: @escaping @MainActor () -> Void) {
        self.onActivity = onActivity
        super.init(target: nil, action: nil)
        cancelsTouchesInView = false
        delaysTouchesBegan = false
        delaysTouchesEnded = false
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        onActivity()
        state = .failed
    }
}

/// Puts a `UserActivityRecognizer` on the window it is shown in. Sheets and
/// full-screen covers are presented in that same window, so touches in them
/// count too, which a SwiftUI gesture on the root view does not see.
private struct WindowActivityProbe: UIViewRepresentable {
    let onActivity: @MainActor () -> Void

    func makeUIView(context: Context) -> ProbeView {
        let view = ProbeView()
        view.onActivity = onActivity
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: ProbeView, context: Context) {
        view.onActivity = onActivity
    }

    final class ProbeView: UIView {
        var onActivity: @MainActor () -> Void = {}
        private var recognizer: UserActivityRecognizer?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if let recognizer {
                recognizer.view?.removeGestureRecognizer(recognizer)
                self.recognizer = nil
            }
            guard let window else { return }
            let recognizer = UserActivityRecognizer { [weak self] in
                self?.onActivity()
            }
            window.addGestureRecognizer(recognizer)
            self.recognizer = recognizer
        }
    }
}
#endif

public extension View {
    /// Calls `onActivity` whenever the user touches anything in the window,
    /// including presented sheets, or types into a text field, so the idle
    /// auto-lock only counts time the user is really away.
    func dernUserActivity(_ onActivity: @escaping @MainActor () -> Void) -> some View {
        #if canImport(UIKit)
        return background(WindowActivityProbe(onActivity: onActivity))
            .onReceive(NotificationCenter.default.publisher(for: UITextField.textDidChangeNotification)) { _ in
                onActivity()
            }
            .onReceive(NotificationCenter.default.publisher(for: UITextView.textDidChangeNotification)) { _ in
                onActivity()
            }
        #else
        return self
        #endif
    }
}
