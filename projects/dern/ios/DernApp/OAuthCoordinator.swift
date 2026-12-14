import AuthenticationServices
import DernKit
import Foundation
#if canImport(UIKit)
import UIKit
#endif

/// Presents PDS OAuth browser authentication via `ASWebAuthenticationSession`
/// while Dern's Rust loopback server listens on `127.0.0.1`, and bridges
/// UniFFI setup/pairing/re-authorization callbacks onto Swift concurrency.
public final class OAuthPresentationController: @unchecked Sendable {
    private let lock = NSLock()
    #if canImport(UIKit)
    private var activeSession: ASWebAuthenticationSession?
    private var activeSessionToken: UUID?
    private var anchorProvider: WindowPresentationContextProvider?
    #endif

    public init() {}

    /// Opens the sign-in page and returns `true`, or returns `false` without
    /// opening anything when `OAuthURLPolicy` refuses the URL. A refusal also
    /// calls `onCancel`, so a caller is never left waiting for a sign-in that
    /// was never shown.
    @MainActor
    @discardableResult
    public func openAuthSession(urlString: String, onCancel: (@Sendable () -> Void)? = nil) -> Bool {
        // Only https sign-in pages with a host and no user information, for
        // the browser sheet and its fallback alike (`OAuthURLPolicy`).
        guard let url = OAuthURLPolicy.allowedURL(urlString) else {
            onCancel?()
            return false
        }
        #if canImport(UIKit)
        dismissActiveSession()
        let provider = WindowPresentationContextProvider()
        let token = UUID()
        // A sentinel scheme lets ASWebAuthenticationSession deliver the
        // loopback http://127.0.0.1:<port>/callback request directly to Rust's
        // Loopback listener; we cancel the sheet once Rust receives the code.
        let session = ASWebAuthenticationSession(
            url: url,
            callbackURLScheme: "dern-loopback-sentinel"
        ) { [weak self] _, error in
            let wasActive = self?.clearSessionIfMatching(token) ?? false
            if wasActive,
               let authErr = error as? ASWebAuthenticationSessionError,
               authErr.code == .canceledLogin {
                onCancel?()
            }
        }
        session.presentationContextProvider = provider
        session.prefersEphemeralWebBrowserSession = false

        lock.lock()
        activeSession = session
        activeSessionToken = token
        anchorProvider = provider
        lock.unlock()

        if !session.start() {
            _ = clearSessionIfMatching(token)
            UIApplication.shared.open(url)
        }
        return true
        #else
        return false
        #endif
    }

    @MainActor
    public func dismissActiveSession() {
        #if canImport(UIKit)
        lock.lock()
        let session = activeSession
        activeSession = nil
        activeSessionToken = nil
        anchorProvider = nil
        lock.unlock()
        session?.cancel()
        #endif
    }

    private func clearSessionIfMatching(_ token: UUID) -> Bool {
        #if canImport(UIKit)
        lock.lock()
        defer { lock.unlock() }
        guard activeSessionToken == token else {
            return false
        }
        activeSession = nil
        activeSessionToken = nil
        anchorProvider = nil
        return true
        #else
        return false
        #endif
    }
}

#if canImport(UIKit)
private final class WindowPresentationContextProvider: NSObject, ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let foregroundScene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        if let keyWindow = foregroundScene?.windows.first(where: { $0.isKeyWindow }) {
            return keyWindow
        }
        if let firstWindow = foregroundScene?.windows.first {
            return firstWindow
        }
        if let foregroundScene {
            return ASPresentationAnchor(windowScene: foregroundScene)
        }
        return ASPresentationAnchor()
    }
}
#endif

/// UniFFI `SetupListener` implementation bridging Rust pairing/sign-in callbacks
/// to `@MainActor` SwiftUI state and blocking safely on SAS code confirmation.
public final class IOSSetupListener: SetupListener, @unchecked Sendable {
    private let onOpenSignIn: @Sendable (String) -> Void
    private let onShowTicket: @Sendable (String) -> Void
    private let onRequestApproval: @Sendable (String) -> Void
    private let decisionLock = NSLock()
    private var pendingSemaphore: DispatchSemaphore?
    private var pendingDecision = false

    public init(
        onOpenSignIn: @escaping @Sendable (String) -> Void,
        onShowTicket: @escaping @Sendable (String) -> Void,
        onRequestApproval: @escaping @Sendable (String) -> Void
    ) {
        self.onOpenSignIn = onOpenSignIn
        self.onShowTicket = onShowTicket
        self.onRequestApproval = onRequestApproval
    }

    public func openSignIn(url: String) {
        onOpenSignIn(url)
    }

    public func showTicket(ticket: String) {
        onShowTicket(ticket)
    }

    public func approvePairingCode(code: String) -> Bool {
        let sem = DispatchSemaphore(value: 0)
        decisionLock.lock()
        pendingSemaphore = sem
        pendingDecision = false
        decisionLock.unlock()

        onRequestApproval(code)
        sem.wait()

        decisionLock.lock()
        let approved = pendingDecision
        pendingSemaphore = nil
        decisionLock.unlock()
        return approved
    }

    public func resolveApproval(_ approved: Bool) {
        decisionLock.lock()
        pendingDecision = approved
        let sem = pendingSemaphore
        decisionLock.unlock()
        sem?.signal()
    }
}

/// UniFFI `SignInListener` implementation for re-authorizing an expired PDS session.
public final class IOSSignInListener: SignInListener, @unchecked Sendable {
    private let onOpenSignIn: @Sendable (String) -> Void

    public init(onOpenSignIn: @escaping @Sendable (String) -> Void) {
        self.onOpenSignIn = onOpenSignIn
    }

    public func openSignIn(url: String) {
        onOpenSignIn(url)
    }
}

/// UniFFI `SponsorListener` implementation for adding a new device from this iPhone.
public final class IOSSponsorListener: SponsorListener, @unchecked Sendable {
    private let onShowTicket: @Sendable (String) -> Void
    private let onRequestApproval: @Sendable (String, String, String) -> Void
    private let decisionLock = NSLock()
    private var pendingSemaphore: DispatchSemaphore?
    private var pendingDecision = false

    public init(
        onShowTicket: @escaping @Sendable (String) -> Void,
        onRequestApproval: @escaping @Sendable (String, String, String) -> Void
    ) {
        self.onShowTicket = onShowTicket
        self.onRequestApproval = onRequestApproval
    }

    public func showTicket(ticket: String) {
        onShowTicket(ticket)
    }

    public func approve(name: String, kind: String, code: String) -> Bool {
        let sem = DispatchSemaphore(value: 0)
        decisionLock.lock()
        pendingSemaphore = sem
        pendingDecision = false
        decisionLock.unlock()

        onRequestApproval(name, kind, code)
        sem.wait()

        decisionLock.lock()
        let approved = pendingDecision
        pendingSemaphore = nil
        decisionLock.unlock()
        return approved
    }

    public func resolveApproval(_ approved: Bool) {
        decisionLock.lock()
        pendingDecision = approved
        let sem = pendingSemaphore
        decisionLock.unlock()
        sem?.signal()
    }
}
