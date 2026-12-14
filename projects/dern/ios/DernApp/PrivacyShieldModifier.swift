import DernKit
import SwiftUI
#if canImport(UIKit)
import UIKit
import UIKit.UIGestureRecognizerSubclass
#endif

/// Covers the scene with an opaque privacy cover while it is not active
/// (from `willResignActiveNotification`, so iOS App Switcher snapshots never
/// capture visible secrets) and while its screen is recorded, mirrored or
/// shared, and drives background/idle auto-lock plus
/// `protectedDataWillBecomeUnavailable` locking. It is applied to the root of
/// every `WindowGroup` scene, so each iPad window has its own cover.
public struct PrivacyShieldModifier: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    let isUnlocked: Bool
    let onAppBackgrounded: () -> Void
    let onCheckAutoLock: () -> Void
    let onImmediateLock: () -> Void

    @State private var shield = PrivacyShieldState()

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
        let covered = shield.coversContent(isUnlocked: isUnlocked)
        // No animation: a fading cover could be snapshotted half transparent.
        ZStack {
            content
                .disabled(covered)
                .accessibilityHidden(covered)

            if covered {
                PrivacyCover()
            }
        }
        #if canImport(UIKit)
        .background(
            SceneCaptureProbe { captured in
                // Capture only covers the scene; it never locks.
                shield.screenIsCaptured = captured
            }
        )
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            shield.sceneIsActive = false
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
            shield.sceneIsActive = true
            onCheckAutoLock()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataWillBecomeUnavailableNotification)) { _ in
            onImmediateLock()
        }
        #endif
        .onChange(of: scenePhase) { _, phase in
            switch phase {
            case .inactive:
                shield.sceneIsActive = false
            case .background:
                shield.sceneIsActive = false
                onAppBackgrounded()
            case .active:
                shield.sceneIsActive = true
                onCheckAutoLock()
            @unknown default:
                shield.sceneIsActive = false
            }
        }
    }
}

/// An opaque cover in the system background colour: unlike a blur, large text
/// under it can never stay legible in a snapshot or a recording.
private struct PrivacyCover: View {
    var body: some View {
        Rectangle()
            .fill(.background)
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
            .accessibilityHidden(true)
    }
}

#if canImport(UIKit)
/// Reports whether the screen of the scene it is shown in is being captured
/// (recorded, mirrored, shared or sent over AirPlay). It follows the scene's
/// `UITraitCollection.sceneCaptureState` and, as a second signal, the
/// screen's `isCaptured` through `UIScreen.capturedDidChangeNotification`.
private struct SceneCaptureProbe: UIViewRepresentable {
    let onChange: @MainActor (Bool) -> Void

    func makeUIView(context: Context) -> ProbeView {
        let view = ProbeView(frame: .zero)
        view.onChange = onChange
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: ProbeView, context: Context) {
        view.onChange = onChange
    }

    final class ProbeView: UIView {
        var onChange: @MainActor (Bool) -> Void = { _ in }
        private var lastReported: Bool?

        override init(frame: CGRect) {
            super.init(frame: frame)
            _ = registerForTraitChanges([UITraitSceneCaptureState.self], action: #selector(captureStateChanged))
            NotificationCenter.default.addObserver(
                self,
                selector: #selector(captureStateChanged),
                name: UIScreen.capturedDidChangeNotification,
                object: nil
            )
        }

        required init?(coder: NSCoder) {
            return nil
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            captureStateChanged()
        }

        @objc private func captureStateChanged() {
            let sceneCaptured = traitCollection.sceneCaptureState == .active
            let screenCaptured = window?.windowScene?.screen.isCaptured ?? false
            let captured = sceneCaptured || screenCaptured
            guard captured != lastReported else { return }
            lastReported = captured
            // Deliver outside the current layout pass, so SwiftUI state is
            // never modified during a view update.
            Task { @MainActor [weak self] in
                self?.onChange(captured)
            }
        }
    }
}
#endif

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
