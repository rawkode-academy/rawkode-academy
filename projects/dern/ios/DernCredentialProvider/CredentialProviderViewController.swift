import AuthenticationServices
import DernKit
import Security
import SwiftUI

enum ExtensionFlowMode {
    case loading
    case configuration
    case passwordList(identifiers: [ASCredentialServiceIdentifier])
    case passkeyAndPasswordList(
        identifiers: [ASCredentialServiceIdentifier],
        rpId: String,
        clientDataHash: Data,
        allowedCredentials: [Data],
        userVerificationPreference: ASAuthorizationPublicKeyCredentialUserVerificationPreference
    )
    case oneTimeCodeList(identifiers: [ASCredentialServiceIdentifier])
    case providePassword(request: ASPasswordCredentialRequest)
    case providePasskey(
        rpId: String,
        userName: String,
        credentialId: Data,
        clientDataHash: Data,
        allowedCredentials: [Data],
        recordIdentifier: String?,
        userVerificationPreference: ASAuthorizationPublicKeyCredentialUserVerificationPreference
    )
    case provideOneTimeCode(identifier: ASCredentialServiceIdentifier?, label: String, recordIdentifier: String?)
    case registerPasskey(
        rpId: String,
        userName: String,
        userHandle: Data,
        clientDataHash: Data,
        supportedAlgorithms: [Int64],
        excludedCredentials: [Data],
        userVerificationPreference: ASAuthorizationPublicKeyCredentialUserVerificationPreference
    )
    case error(String)
}

@MainActor
final class CredentialProviderCoordinator {
    let client: DernClient
    let enclave: SecureEnclaveVault
    let sessionStore: AppGroupSessionStore

    init() {
        AppGroupConfig.hardenEnvironment()
        let rootDir = (try? AppGroupConfig.containerRootURL())
            ?? FileManager.default.temporaryDirectory
        let homeDir = (try? AppGroupConfig.vaultHomeURL())
            ?? rootDir.appendingPathComponent("vault", isDirectory: true)
        self.client = DernClient(home: homeDir.path)
        self.enclave = SecureEnclaveVault(containerDir: rootDir)
        self.sessionStore = AppGroupSessionStore(containerDir: rootDir)
    }

    func unlockWithSecureEnclave() async throws {
        var key = try await enclave.unwrapDeviceKey(reason: "Unlock Dern AutoFill")
        defer {
            if !key.isEmpty {
                key.resetBytes(in: 0..<key.count)
            }
        }
        _ = try await client.unlock(protection: .deviceKey(key: key))
    }

    func unlockWithPassphrase(_ passphrase: String) async throws {
        _ = try await client.unlock(protection: .passphrase(passphrase: passphrase))
    }

    func verifyPasskeyCeremony(reason: String, challenge: Data) async throws -> Bool {
        try await enclave.verifyUserForPasskeyCeremony(reason: reason, challenge: challenge)
    }
}

final class CredentialProviderViewController: ASCredentialProviderViewController {
    private var coordinator: CredentialProviderCoordinator?
    private var hostingController: UIHostingController<ExtensionRootView>?

    override func viewDidLoad() {
        super.viewDidLoad()
        coordinator = CredentialProviderCoordinator()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        let coord = coordinator
        Task {
            await coord?.client.lock()
        }
    }

    // MARK: - ASCredentialProviderViewController Entry Points

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        presentFlow(.passwordList(identifiers: serviceIdentifiers))
    }

    @available(iOS 17.0, *)
    override func prepareCredentialList(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        requestParameters: ASPasskeyCredentialRequestParameters
    ) {
        presentFlow(
            .passkeyAndPasswordList(
                identifiers: serviceIdentifiers,
                rpId: requestParameters.relyingPartyIdentifier,
                clientDataHash: requestParameters.clientDataHash,
                allowedCredentials: requestParameters.allowedCredentials,
                userVerificationPreference: requestParameters.userVerificationPreference
            )
        )
    }

    @available(iOS 18.0, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        presentFlow(.oneTimeCodeList(identifiers: serviceIdentifiers))
    }

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        // Always require explicit user verification inside the extension UI so
        // biometrics/passphrase cannot be bypassed silently.
        cancelWithUserInteractionRequired()
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
        if let passwordReq = credentialRequest as? ASPasswordCredentialRequest {
            presentFlow(.providePassword(request: passwordReq))
            return
        }

        if #available(iOS 17.0, *),
           let passkeyReq = credentialRequest as? ASPasskeyCredentialRequest,
           let identity = passkeyReq.credentialIdentity as? ASPasskeyCredentialIdentity {
            presentFlow(
                .providePasskey(
                    rpId: identity.relyingPartyIdentifier,
                    userName: identity.userName,
                    credentialId: identity.credentialID,
                    clientDataHash: passkeyReq.clientDataHash,
                    allowedCredentials: [],
                    recordIdentifier: identity.recordIdentifier,
                    userVerificationPreference: passkeyReq.userVerificationPreference
                )
            )
            return
        }

        if #available(iOS 18.0, *),
           let otpReq = credentialRequest as? ASOneTimeCodeCredentialRequest,
           let identity = otpReq.credentialIdentity as? ASOneTimeCodeCredentialIdentity {
            presentFlow(
                .provideOneTimeCode(
                    identifier: identity.serviceIdentifier,
                    label: identity.label,
                    recordIdentifier: identity.recordIdentifier
                )
            )
            return
        }

        cancelWithError(.failed)
    }

    @available(iOS 17.0, *)
    override func prepareInterface(forPasskeyRegistration registrationRequest: any ASCredentialRequest) {
        guard let req = registrationRequest as? ASPasskeyCredentialRequest,
              let identity = req.credentialIdentity as? ASPasskeyCredentialIdentity else {
            cancelWithError(.failed)
            return
        }
        let algs = req.supportedAlgorithms.map { Int64($0.rawValue) }
        let excluded = req.excludedCredentials?.map(\.credentialID) ?? []
        presentFlow(
            .registerPasskey(
                rpId: identity.relyingPartyIdentifier,
                userName: identity.userName,
                userHandle: identity.userHandle,
                clientDataHash: req.clientDataHash,
                supportedAlgorithms: algs.isEmpty ? [-7, -8] : algs,
                excludedCredentials: excluded,
                userVerificationPreference: req.userVerificationPreference
            )
        )
    }

    override func prepareInterfaceForExtensionConfiguration() {
        presentFlow(.configuration)
    }

    // MARK: - Hosting & Completion Helpers

    private func presentFlow(_ flow: ExtensionFlowMode) {
        let coord = coordinator ?? {
            let created = CredentialProviderCoordinator()
            coordinator = created
            return created
        }()

        let rootView = ExtensionRootView(
            coordinator: coord,
            flow: flow,
            onSelectPassword: { [weak self] user, password in
                let cred = ASPasswordCredential(user: user, password: password)
                self?.extensionContext.completeRequest(withSelectedCredential: cred) { _ in }
            },
            onCompletePasskeyAssertion: { [weak self] assertion, clientDataHash in
                guard let self else { return }
                if #available(iOS 17.0, *) {
                    guard let userHandle = Data(base64URLEncoded: assertion.userHandleB64),
                          let signature = Data(base64URLEncoded: assertion.signatureB64),
                          let authData = Data(base64URLEncoded: assertion.authenticatorDataB64),
                          let credID = Data(base64URLEncoded: assertion.credentialIdB64) else {
                        self.cancelWithError(.failed)
                        return
                    }
                    let cred = ASPasskeyAssertionCredential(
                        userHandle: userHandle,
                        relyingParty: assertion.rpId,
                        signature: signature,
                        clientDataHash: clientDataHash,
                        authenticatorData: authData,
                        credentialID: credID
                    )
                    self.extensionContext.completeAssertionRequest(using: cred) { _ in }
                } else {
                    self.cancelWithError(.failed)
                }
            },
            onCompletePasskeyRegistration: { [weak self] created, clientDataHash in
                guard let self else { return }
                if #available(iOS 17.0, *) {
                    guard let credID = Data(base64URLEncoded: created.credentialIdB64),
                          let attestation = Data(base64URLEncoded: created.attestationObjectB64) else {
                        self.cancelWithError(.failed)
                        return
                    }
                    let cred = ASPasskeyRegistrationCredential(
                        relyingParty: created.rpId,
                        clientDataHash: clientDataHash,
                        credentialID: credID,
                        attestationObject: attestation
                    )
                    self.extensionContext.completeRegistrationRequest(using: cred) { _ in }
                } else {
                    self.cancelWithError(.failed)
                }
            },
            onCompleteOneTimeCode: { [weak self] code in
                guard let self else { return }
                if #available(iOS 18.0, *) {
                    let cred = ASOneTimeCodeCredential(code: code)
                    self.extensionContext.completeOneTimeCodeRequest(using: cred) { _ in }
                } else {
                    self.cancelWithError(.failed)
                }
            },
            onCompleteConfiguration: { [weak self] in
                self?.extensionContext.completeExtensionConfigurationRequest()
            },
            onCancel: { [weak self] in
                self?.cancelWithError(.userCanceled)
            }
        )

        if let existing = hostingController {
            existing.willMove(toParent: nil)
            existing.view.removeFromSuperview()
            existing.removeFromParent()
        }

        let host = UIHostingController(rootView: rootView)
        addChild(host)
        host.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: view.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        host.didMove(toParent: self)
        hostingController = host
    }

    private func cancelWithUserInteractionRequired() {
        extensionContext.cancelRequest(
            withError: NSError(
                domain: ASExtensionErrorDomain,
                code: ASExtensionError.Code.userInteractionRequired.rawValue
            )
        )
    }

    private func cancelWithError(_ code: ASExtensionError.Code) {
        extensionContext.cancelRequest(
            withError: NSError(
                domain: ASExtensionErrorDomain,
                code: code.rawValue
            )
        )
    }
}
