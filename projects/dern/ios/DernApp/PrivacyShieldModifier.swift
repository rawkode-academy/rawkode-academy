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
///
/// The cover is drawn twice. Inside the root view it disables and hides the
/// content from accessibility. Above everything, `SceneShieldProbe` shows a
/// separate `UIWindow` over the scene, because sheets, full-screen covers and
/// alerts are presented above the root view, where a cover inside it cannot
/// reach: the item editor, an attachment preview, the generator and the
/// add-device ticket are all sheets.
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
            SceneShieldProbe(isUnlocked: isUnlocked, covered: covered) { captured in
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
struct PrivacyCover: View {
    var body: some View {
        Rectangle()
            #if canImport(UIKit)
            .fill(Color(uiColor: .systemBackground))
            #else
            .fill(Color.black)
            #endif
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
/// Watches the window scene it is shown in and puts an opaque cover window
/// above every other window of that scene (sheets, full-screen covers and
/// alerts included) while the vault is unlocked and the scene is inactive or
/// its screen is captured.
///
/// It reports capture (`UITraitCollection.sceneCaptureState`, and as a second
/// signal the screen's `isCaptured` through
/// `UIScreen.capturedDidChangeNotification`) back to SwiftUI, and it raises
/// the cover itself, synchronously, from `UIScene.willDeactivateNotification`
/// and from trait changes, so the cover is up before the system takes its
/// app-switcher snapshot rather than on the next SwiftUI update.
struct SceneShieldProbe: UIViewRepresentable {
    let isUnlocked: Bool
    let covered: Bool
    let onCaptureChange: @MainActor (Bool) -> Void

    func makeUIView(context: Context) -> ProbeView {
        let view = ProbeView(frame: .zero)
        view.isUserInteractionEnabled = false
        view.update(isUnlocked: isUnlocked, covered: covered, onCaptureChange: onCaptureChange)
        return view
    }

    func updateUIView(_ view: ProbeView, context: Context) {
        view.update(isUnlocked: isUnlocked, covered: covered, onCaptureChange: onCaptureChange)
    }

    static func dismantleUIView(_ view: ProbeView, coordinator: ()) {
        view.removeCoverWindow()
    }

    final class ProbeView: UIView {
        private var onCaptureChange: @MainActor (Bool) -> Void = { _ in }
        private var isUnlocked = false
        private var shieldCovers = false
        private var sceneIsActive = true
        private var lastReportedCapture: Bool?
        private weak var observedScene: UIWindowScene?
        /// The cover window, kept while this view is in a scene.
        private(set) var coverWindow: UIWindow?

        override init(frame: CGRect) {
            super.init(frame: frame)
            _ = registerForTraitChanges([UITraitSceneCaptureState.self], action: #selector(captureStateChanged))
            let center = NotificationCenter.default
            center.addObserver(
                self,
                selector: #selector(captureStateChanged),
                name: UIScreen.capturedDidChangeNotification,
                object: nil
            )
            center.addObserver(
                self,
                selector: #selector(sceneWillDeactivate(_:)),
                name: UIScene.willDeactivateNotification,
                object: nil
            )
            center.addObserver(
                self,
                selector: #selector(sceneDidActivate(_:)),
                name: UIScene.didActivateNotification,
                object: nil
            )
        }

        required init?(coder: NSCoder) {
            fatalError("init(coder:) is not supported")
        }

        func update(isUnlocked: Bool, covered: Bool, onCaptureChange: @escaping @MainActor (Bool) -> Void) {
            self.onCaptureChange = onCaptureChange
            self.isUnlocked = isUnlocked
            shieldCovers = covered
            applyCover()
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            let scene = window?.windowScene
            if scene !== observedScene {
                removeCoverWindow()
                observedScene = scene
                sceneIsActive = scene.map { $0.activationState == .foregroundActive } ?? true
            }
            captureStateChanged()
        }

        @objc private func sceneWillDeactivate(_ notification: Notification) {
            guard let scene = notification.object as? UIWindowScene, scene === observedScene else { return }
            sceneIsActive = false
            applyCover()
        }

        @objc private func sceneDidActivate(_ notification: Notification) {
            guard let scene = notification.object as? UIWindowScene, scene === observedScene else { return }
            sceneIsActive = true
            applyCover()
        }

        @objc private func captureStateChanged() {
            let captured = isCaptured
            applyCover()
            guard captured != lastReportedCapture else { return }
            lastReportedCapture = captured
            // Deliver outside the current layout pass, so SwiftUI state is
            // never modified during a view update.
            Task { @MainActor [weak self] in
                self?.onCaptureChange(captured)
            }
        }

        private var isCaptured: Bool {
            let sceneCaptured = traitCollection.sceneCaptureState == .active
            let screenCaptured = window?.windowScene?.screen.isCaptured ?? false
            return sceneCaptured || screenCaptured
        }

        /// Shows or hides the cover window. SwiftUI's state and this view's
        /// own scene and capture observations are combined with "or", so a
        /// late SwiftUI update can never lower a cover this view raised.
        private func applyCover() {
            guard let scene = observedScene else { return }
            let own = PrivacyShieldState(sceneIsActive: sceneIsActive, screenIsCaptured: isCaptured)
            let covered = shieldCovers || own.coversContent(isUnlocked: isUnlocked)
            if covered {
                let cover = coverWindow ?? Self.makeCoverWindow(for: scene)
                coverWindow = cover
                cover.isHidden = false
            } else {
                coverWindow?.isHidden = true
            }
        }

        func removeCoverWindow() {
            coverWindow?.isHidden = true
            coverWindow = nil
        }

        /// An opaque window above alerts. It is never made key, so focus and
        /// the keyboard stay with the app's window, and it takes every touch
        /// while shown.
        static func makeCoverWindow(for scene: UIWindowScene) -> UIWindow {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = UIWindow.Level(rawValue: UIWindow.Level.alert.rawValue + 1)
            window.backgroundColor = .systemBackground
            let host = UIHostingController(rootView: PrivacyCover())
            host.view.backgroundColor = .systemBackground
            window.rootViewController = host
            window.accessibilityElementsHidden = true
            window.accessibilityIdentifier = PrivacyCoverIdentifier.window
            window.isHidden = true
            return window
        }
    }
}

/// Identifies the cover window in tests.
enum PrivacyCoverIdentifier {
    static let window = "dern.privacyCover"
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
