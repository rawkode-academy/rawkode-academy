import AuthenticationServices
import DernKit
import Observation
import Security
import SwiftUI
import UIKit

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
@Observable
final class ExtensionSessionState {
    var unlocked = false
    var notSetUp = false
    var unlockMethod: UnlockMethod?
    var passphrase = ""
    var busy = false
    var errorMessage: String?
    var privacyCovered = false

    var matchingLogins: [LoginEntry] = []
    var allLogins: [LoginEntry] = []
    var matchingPasskeys: [PasskeySummary] = []
    var matchingTotps: [TotpEntry] = []
    var writableVaults: [VaultSummary] = []
    var selectedVaultRef = ""
    var newPasskeyItemName = ""
    var showAllLogins = false
    var searchQuery = ""

    @ObservationIgnored private(set) var lockGeneration: UInt64 = 0
    @ObservationIgnored private(set) var lastActivityDate = Date()

    func recordActivity() {
        lastActivityDate = Date()
    }

    func wipeAll(cover: Bool = false) {
        lockGeneration &+= 1
        unlocked = false
        passphrase = ""
        busy = false
        if cover {
            privacyCovered = true
        }
        matchingLogins = []
        allLogins = []
        matchingPasskeys = []
        matchingTotps = []
        writableVaults = []
        selectedVaultRef = ""
        newPasskeyItemName = ""
        showAllLogins = false
        searchQuery = ""
    }
}

@MainActor
final class CredentialProviderCoordinator {
    let client: DernClient
    let enclave: SecureEnclaveVault
    let sessionStore: AppGroupSessionStore
    let sessionState = ExtensionSessionState()
    private static let defaultIdleSeconds: TimeInterval = 300
    private static let idleCheckIntervalNanoseconds: UInt64 = 15 * 1_000_000_000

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

    var effectiveIdleTimeout: TimeInterval {
        let configured = sessionStore.load().autoLockTimeoutSeconds
        return configured > 0 ? max(30, configured) : Self.defaultIdleSeconds
    }

    func lockAndWipe(cover: Bool = false) {
        sessionState.wipeAll(cover: cover)
        let clientRef = client
        Task {
            await clientRef.lock()
        }
    }

    func runIdleMonitor() async {
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: Self.idleCheckIntervalNanoseconds)
            guard sessionState.unlocked else { continue }
            let idle = Date().timeIntervalSince(sessionState.lastActivityDate)
            if sessionStore.isAutoLockExpired() || idle >= effectiveIdleTimeout {
                lockAndWipe(cover: true)
            }
        }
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
    // Written only on the main actor; deinit reads it once nothing else can.
    nonisolated(unsafe) private var lockObservers: [NSObjectProtocol] = []

    deinit {
        for observer in lockObservers {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        coordinator = CredentialProviderCoordinator()
        installSecurityObservers()
    }

    private func installSecurityObservers() {
        guard lockObservers.isEmpty else { return }
        let center = NotificationCenter.default
        let handleImmediateLock: @Sendable (Notification) -> Void = { [weak self] note in
            let name = note.name
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.coordinator?.lockAndWipe(cover: true)
                if name == UIApplication.protectedDataWillBecomeUnavailableNotification
                    || name == NSNotification.Name.NSExtensionHostDidEnterBackground {
                    self.cancelWithError(.userCanceled)
                }
            }
        }
        for name in [
            UIApplication.protectedDataWillBecomeUnavailableNotification,
            NSNotification.Name.NSExtensionHostDidEnterBackground,
        ] {
            lockObservers.append(
                center.addObserver(forName: name, object: nil, queue: .main, using: handleImmediateLock)
            )
        }
        // Resigning active also happens while the system shows the Face ID or
        // Touch ID sheet for our own unlock, so it only covers the contents.
        // Locking here would bump the lock generation and drop that unlock.
        // Backgrounding, device lock, disappearing and the idle timer lock.
        let resignedActive = center.addObserver(
            forName: NSNotification.Name.NSExtensionHostWillResignActive,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.coordinator?.sessionState.privacyCovered = true
            }
        }
        lockObservers.append(resignedActive)
        let becameActive = center.addObserver(
            forName: NSNotification.Name.NSExtensionHostDidBecomeActive,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.coordinator?.sessionState.privacyCovered = false
            }
        }
        lockObservers.append(becameActive)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        coordinator?.lockAndWipe(cover: true)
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
        // iOS 17 hands the provider no exclusion list.
        let excluded: [Data]
        if #available(iOS 18.0, *) {
            excluded = req.excludedCredentials?.map(\.credentialID) ?? []
        } else {
            excluded = []
        }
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
