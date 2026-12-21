#if canImport(DernKit) || canImport(dern_mobileFFI)
import AuthenticationServices
import CryptoKit
import Foundation
import UIKit
#if canImport(DernKit)
import DernKit
#endif

/// Synchronous UniFFI callback on a Rust blocking worker. Platform UI stays on the main actor.
final class AccountRecovery: RecoveryProvider, @unchecked Sendable {
    static let domain = "dern.rawkode.academy"

    static func settings(_ device: String) -> RecoverySettings {
        RecoverySettings(rpId: domain, origin: "https://" + domain, deviceName: device, androidOriginalOrigin: nil)
    }

    func assertPasskey(rpId: String, register: Bool, challenge: Data, prfInput: Data) -> RecoveryAssertion? {
        guard #available(iOS 18.0, *), rpId == Self.domain, !Thread.isMainThread else { return nil }
        let result = RecoveryResult()
        let task = Task { @MainActor in
            defer { result.finished.signal() }
            guard let window = UIApplication.shared.connectedScenes
                .compactMap({ $0 as? UIWindowScene })
                .first(where: { $0.activationState == .foregroundActive })?.keyWindow else { return }
            let provider = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: rpId)
            let session = RecoverySession(window)
            var registration: ASAuthorizationPlatformPublicKeyCredentialRegistration?
            if register {
                var random = [UInt8](repeating: 0, count: 64)
                guard SecRandomCopyBytes(kSecRandomDefault, 64, &random) == errSecSuccess else { return }
                let create = provider.createCredentialRegistrationRequest(
                    challenge: Data(random.prefix(32)), name: "Dern", userID: Data(random.suffix(32)))
                create.userVerificationPreference = .required
                create.prf = .checkForSupport
                registration = await session.perform(create) as? ASAuthorizationPlatformPublicKeyCredentialRegistration
                guard registration?.rawAttestationObject != nil, !Task.isCancelled else { return }
            }
            let get = provider.createCredentialAssertionRequest(challenge: challenge)
            get.userVerificationPreference = .required
            get.prf = .inputValues(.init(saltInput1: prfInput, saltInput2: nil), perCredentialInputValues: nil)
            if let registration {
                get.allowedCredentials = [.init(credentialID: registration.credentialID)]
            }
            guard let signed = await session.perform(get) as? ASAuthorizationPlatformPublicKeyCredentialAssertion,
                  registration == nil || registration?.credentialID == signed.credentialID,
                  let key = signed.prf?.first, !Task.isCancelled else { return }
            result.value = RecoveryAssertion(
                id: signed.credentialID, attestation: registration?.rawAttestationObject ?? Data(),
                authenticatorData: signed.rawAuthenticatorData,
                clientDataJson: String(decoding: signed.rawClientDataJSON, as: UTF8.self),
                signature: signed.signature, prf: key.withUnsafeBytes { Data($0) })
        }
        guard result.finished.wait(timeout: .now() + 240) == .success else {
            task.cancel()
            return nil
        }
        return result.value
    }
}

/// Carries a credential through the continuation. The credential is made and read on the main actor only.
private struct CredentialBox: @unchecked Sendable {
    let credential: ASAuthorizationCredential?
}

private final class RecoveryResult: @unchecked Sendable {
    let finished = DispatchSemaphore(value: 0)
    var value: RecoveryAssertion?
}

@MainActor
private final class RecoverySession: NSObject, ASAuthorizationControllerDelegate, ASAuthorizationControllerPresentationContextProviding {
    private let window: UIWindow
    private var pending: CheckedContinuation<CredentialBox, Never>?
    private var controller: ASAuthorizationController?

    init(_ window: UIWindow) { self.window = window }

    func perform(_ request: ASAuthorizationRequest) async -> ASAuthorizationCredential? {
        let box = await withTaskCancellationHandler {
            await withCheckedContinuation { (completion: CheckedContinuation<CredentialBox, Never>) in
                pending = completion
                let ui = ASAuthorizationController(authorizationRequests: [request])
                controller = ui
                ui.delegate = self
                ui.presentationContextProvider = self
                ui.performRequests()
            }
        } onCancel: {
            Task { @MainActor in
                self.controller?.cancel()
                self.finish(nil)
            }
        }
        return box.credential
    }

    func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor { window }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization) {
        if controller === self.controller { finish(authorization.credential) }
    }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: Error) {
        if controller === self.controller { finish(nil) }
    }

    private func finish(_ value: ASAuthorizationCredential?) {
        controller = nil
        let completion = pending
        pending = nil
        completion?.resume(returning: CredentialBox(credential: value))
    }
}
#endif
