import AuthenticationServices
import DernKit
import Foundation
import Observation
#if canImport(UIKit)
import UIKit
#endif

public enum AppLifecycleScreen: Equatable, Sendable {
    case loading
    case welcome
    case locked
    case unlocked
}

public enum ItemFilter: String, CaseIterable, Identifiable, Sendable {
    case active = "Active"
    case favorites = "Favorites"
    case archived = "Archived"
    case trash = "Trash"

    public var id: String { rawValue }
}

public struct SetupProgressState: Equatable, Sendable {
    public var active: Bool = false
    public var message: String = "Resolving account..."
    public var signInURL: String?
    public var ticket: String?
    public var pairingCode: String?
    public var awaitingApproval: Bool = false
}

public struct AddDeviceProgressState: Equatable, Sendable {
    public var running: Bool = false
    public var ticket: String?
    public var peerName: String?
    public var peerKind: String?
    public var pairingCode: String?
    public var addedDevice: DeviceSummary?
}

public enum SharingPromptState: Identifiable, Equatable {
    case compareAccount(check: AccountCheck, joining: Bool, reference: String?, vaultRef: String?, role: String?, nameOrId: String?, expiresIn: UInt64?)
    case showInvite(invite: ShareInvite, did: String)

    public var id: String {
        switch self {
        case .compareAccount(let check, let joining, _, _, _, _, _):
            return "compare-\(check.did)-\(joining)"
        case .showInvite(let invite, let did):
            return "invite-\(did)-\(invite.reference)"
        }
    }
}

#if canImport(dern_mobileFFI)
@Observable
@MainActor
public final class DernAppModel {
    public let client: DernClient
    public let enclave: SecureEnclaveVault
    public let sessionStore: AppGroupSessionStore
    public let oauthController: OAuthPresentationController

    public var screen: AppLifecycleScreen = .loading
    public var busy = false
    public var syncing = false
    public var errorMessage: String?
    public var noticeMessage: String?
    public var sessionExpired = false

    public var setupProgress = SetupProgressState()
    public var addDeviceState = AddDeviceProgressState()
    public var sharingPrompt: SharingPromptState?

    public var account: AccountInfo?
    public var accounts: [AccountProfileSummary] = []
    public var recoveryPasskeys: RecoveryPasskeys?
    public var testedRecoveryHandle: String?
    public var trustAnchor: String?
    public var unlockMethod: UnlockMethod?
    public var sessionPolicy: AppGroupSessionState

    public var vaults: [VaultSummary] = []
    public var selectedVault: VaultSummary?
    public var items: [ItemSummary] = []
    public var archivedItems: [ItemSummary] = []
    public var trashedItems: [ItemSummary] = []
    public var itemFilter: ItemFilter = .active

    public var selectedItem: ItemDetail?
    /// Where `selectedItem` was opened from: the vault, and the id of the item
    /// there. For a shared item that is its link, so it differs from the
    /// vault and id of the item itself.
    public private(set) var openedItem: (vault: String, itemId: String)?
    public var itemTypes: [ItemTypeInfo] = []
    public var itemHistory: [ItemHistoryVersion] = []
    public var itemDiff: [ItemVersionDiffEntry] = []

    public var allTrashedItems: [VaultItemSummary] = []
    public var allArchivedItems: [VaultItemSummary] = []
    public var searchHits: [SearchItemSummary]?
    public var allLogins: [LoginEntry] = []
    public var allPasskeys: [PasskeySummary] = []

    public var members: [MemberInfo] = []
    public var devices: [DeviceSummary] = []
    public var revokePreview: RevokePreview?
    public var lastRevokeResult: RevokeDeviceResult?

    public var pendingWrites: [PendingWriteSummary] = []
    public var vaultConflicts: [VaultConflictEntry] = []
    public var outboxFlush: OutboxFlushSummary?

    public var watchtowerReport: WatchtowerReportInfo?
    public var watchtowerBreachCheckEnabled = false
    public var generatorHistory: [GeneratorHistoryInfo] = []

    public var importPreview: ImportPreviewInfo?
    public var importApplyResult: ImportApplyResult?
    public var autoFillEnabled = false

    public var pdsPurgePreview: PdsPurgeSummary?
    public var pdsPurgeFromSignIn = false
    public var pdsPurgeHandle: String?
    public var pdsPurgeLoading = false
    public var pdsResetBanner: String?

    @ObservationIgnored public private(set) var lockGeneration: UInt64 = 0
    private var setupTask: Task<Void, Never>?
    private var setupListener: IOSSetupListener?
    private var addDeviceTask: Task<Void, Never>?
    private var sponsorListener: IOSSponsorListener?
    private var reauthTask: Task<Void, Never>?
    private var pdsPurgeTask: Task<Void, Never>?
    private var lastActivityDate = Date()

    public var defaultDeviceName: String {
        #if canImport(UIKit)
        UIDevice.current.name
        #else
        Host.current().localizedName ?? "iPhone"
        #endif
    }

    public var deviceAuthAvailable: Bool { enclave.deviceAuthAvailable }
    public var strongBiometryAvailable: Bool { enclave.strongBiometryAvailable }

    public init() {
        AppGroupConfig.hardenEnvironment()
        let rootDir = (try? AppGroupConfig.containerRootURL())
            ?? FileManager.default.temporaryDirectory
        let homeDir = (try? AppGroupConfig.vaultHomeURL())
            ?? rootDir.appendingPathComponent("vault", isDirectory: true)
        self.client = DernClient(home: homeDir.path)
        self.enclave = SecureEnclaveVault(containerDir: rootDir)
        self.sessionStore = AppGroupSessionStore(containerDir: rootDir)
        self.oauthController = OAuthPresentationController()
        self.sessionPolicy = self.sessionStore.load()
    }

    public func bootstrap() async {
        unlockMethod = try? client.unlockMethod()
        await refreshAutoFillState()
        switch await client.status() {
        case .notSetUp:
            screen = .welcome
        case .locked:
            screen = .locked
        case .unlocked:
            screen = .unlocked
            await loadUnlockedWorkspace(syncNetwork: true)
        }
    }

    public func refreshAutoFillState() async {
        let state = await ASCredentialIdentityStore.shared.state()
        autoFillEnabled = state.isEnabled
    }

    // MARK: - Lifecycle & Auto-Lock

    public func recordUserActivity() {
        lastActivityDate = Date()
    }

    public func onAppBackgrounded() {
        sessionStore.markBackgrounded()
        if sessionPolicy.lockOnBackground && sessionPolicy.autoLockTimeoutSeconds <= 0 {
            lockNow()
        }
    }

    public func checkAutoLockDeadline() {
        Task { @MainActor in
            await refreshAutoFillState()
        }
        guard screen == .unlocked else { return }
        let idleExpired = Date().timeIntervalSince(lastActivityDate) >= max(30, sessionPolicy.autoLockTimeoutSeconds)
        if sessionStore.isAutoLockExpired() || idleExpired {
            lockNow()
            return
        }
        sessionStore.clearBackgrounded()
        lastActivityDate = Date()
    }

    /// How often the foreground idle check runs.
    private static let idleCheckIntervalNanoseconds: UInt64 = 15 * 1_000_000_000

    /// The idle time in front after which the foreground check locks when
    /// the auto-lock setting gives none: "Immediately" (0) means lock as the
    /// app leaves the screen, not after a few seconds in front of the user.
    private static let defaultForegroundIdleSeconds: TimeInterval = 300

    /// How long the unlocked app may stay in front without user activity.
    /// An add-device session waits on another device, so it gets at least
    /// the default before the idle lock cancels it.
    var foregroundIdleTimeout: TimeInterval {
        let configured = sessionPolicy.autoLockTimeoutSeconds
        let timeout = configured > 0 ? max(30, configured) : Self.defaultForegroundIdleSeconds
        if addDeviceState.running {
            return max(timeout, Self.defaultForegroundIdleSeconds)
        }
        return timeout
    }

    /// Locks once the unlocked app has gone without user activity for the
    /// foreground idle timeout. Unlike `checkAutoLockDeadline`, it never
    /// counts the check itself as activity, so it can run on a timer.
    public func checkIdleDeadline() {
        guard screen == .unlocked else { return }
        let idle = Date().timeIntervalSince(lastActivityDate)
        if idle >= foregroundIdleTimeout {
            lockNow()
        }
    }

    /// Re-checks the idle deadline while the app stays in the foreground, so
    /// the vault locks after the timeout even when nothing backgrounds the
    /// app. Runs until the calling task is cancelled.
    public func runForegroundIdleLock() async {
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: Self.idleCheckIntervalNanoseconds)
            checkIdleDeadline()
        }
    }

    public func lockNow() {
        lockGeneration &+= 1
        openItemGeneration &+= 1
        setupTask?.cancel()
        addDeviceTask?.cancel()
        reauthTask?.cancel()
        pdsPurgeTask?.cancel()
        setupListener?.resolveApproval(false)
        sponsorListener?.resolveApproval(false)
        oauthController.dismissActiveSession()

        #if canImport(UIKit)
        AppClipboard.manager.clearIfSensitive()
        #endif
        sessionStore.clearBackgrounded()
        wipeInMemoryState()

        Task {
            await client.lock()
        }

        if screen != .welcome {
            screen = .locked
        }
    }

    private func wipeInMemoryState() {
        account = nil
        accounts = []
        recoveryPasskeys = nil
        testedRecoveryHandle = nil
        trustAnchor = nil
        vaults = []
        selectedVault = nil
        items = []
        archivedItems = []
        trashedItems = []
        selectedItem = nil
        itemTypes = []
        itemHistory = []
        itemDiff = []
        allTrashedItems = []
        allArchivedItems = []
        searchHits = nil
        allLogins = []
        allPasskeys = []
        members = []
        devices = []
        revokePreview = nil
        lastRevokeResult = nil
        pendingWrites = []
        vaultConflicts = []
        outboxFlush = nil
        watchtowerReport = nil
        watchtowerBreachCheckEnabled = false
        generatorHistory = []
        importPreview = nil
        importApplyResult = nil
        sharingPrompt = nil
        pdsPurgePreview = nil
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = nil
        pdsPurgeLoading = false
        sessionExpired = false
        setupProgress = SetupProgressState()
        addDeviceState = AddDeviceProgressState()
    }

    public func isLooseningAutoLockPolicy(timeoutSeconds: TimeInterval, lockOnBackground: Bool) -> Bool {
        let current = sessionPolicy
        if (current.autoLockTimeoutSeconds == 0 && timeoutSeconds > 0)
            || (current.autoLockTimeoutSeconds > 0 && timeoutSeconds > current.autoLockTimeoutSeconds) {
            return true
        }
        return current.lockOnBackground && !lockOnBackground
    }

    public func updateAutoLockPolicy(
        timeoutSeconds: TimeInterval,
        lockOnBackground: Bool,
        currentPassphrase: String? = nil
    ) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        if isLooseningAutoLockPolicy(timeoutSeconds: timeoutSeconds, lockOnBackground: lockOnBackground) {
            await performBusyAction {
                let method = unlockMethod ?? (try? client.unlockMethod())
                if method == .passphrase {
                    guard let currentPassphrase, !currentPassphrase.isEmpty else {
                        throw SecureEnclaveError.userVerificationFailed(
                            "Enter your local unlock passphrase to loosen Auto-Lock."
                        )
                    }
                    _ = try await self.verifyPassphraseReauth(scope: .loosenPolicy, passphrase: currentPassphrase)
                } else {
                    try await self.withReauthorizedProtection(
                        passphrase: currentPassphrase,
                        reason: "Confirm your identity before loosening Auto-Lock"
                    ) { _ in }
                }
                guard lockGen == self.lockGeneration, self.screen == .unlocked else { return }
                if let updated = try? self.sessionStore.update({ state in
                    state.autoLockTimeoutSeconds = timeoutSeconds
                    state.lockOnBackground = lockOnBackground
                }) {
                    self.sessionPolicy = updated
                }
            }
            return
        }
        if let updated = try? sessionStore.update({ state in
            state.autoLockTimeoutSeconds = timeoutSeconds
            state.lockOnBackground = lockOnBackground
        }) {
            sessionPolicy = updated
        }
    }

    // MARK: - Onboarding, Pairing & Recovery

    public func setupPasskeys(handle: String, credentials: UInt8?, deviceName: String,
                              passphrase: String?, requireCurrentBiometry: Bool) {
        guard #available(iOS 18.0, *) else {
            errorMessage = "Account passkeys require iOS 18 or later with PRF support."
            return
        }
        runSetup({ protection, listener in
            let mode: PasskeySetup = credentials.map { .create(count: $0) } ?? .recover
            let result = try await self.client.setupWithPasskeys(
                handle: handle.trimmingCharacters(in: .whitespacesAndNewlines),
                settings: AccountRecovery.settings(deviceName), mode: mode,
                protection: protection, listener: listener, provider: AccountRecovery())
            if !result.unavailable.isEmpty {
                self.noticeMessage = "Some vaults could not be recovered. Check vault access before continuing."
            }
            return result.account
        }, passphrase: passphrase, requireCurrentBiometry: requireCurrentBiometry)
    }

    public func pairDevice(
        handle: String,
        deviceName: String,
        passphrase: String?,
        requireCurrentBiometry: Bool,
        ticket: String?
    ) {
        runSetup({ protection, listener in
            try await self.client.pair(
                handle: handle.trimmingCharacters(in: .whitespacesAndNewlines),
                deviceName: deviceName.trimmingCharacters(in: .whitespacesAndNewlines),
                protection: protection,
                ticket: ticket?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
                listener: listener
            )
        }, passphrase: passphrase, requireCurrentBiometry: requireCurrentBiometry)
    }

    private func runSetup(
        _ operation: @escaping (Protection, IOSSetupListener) async throws -> AccountInfo,
        passphrase: String?,
        requireCurrentBiometry: Bool
    ) {
        setupTask?.cancel()
        errorMessage = nil
        setupProgress = SetupProgressState(active: true, message: "Resolving account and starting OAuth...")

        setupTask = Task {
            var staged: StagedDeviceKey?
            let listener = makeSetupListener()
            self.setupListener = listener
            do {
                let protection: Protection
                if let passphrase {
                    protection = .passphrase(passphrase: passphrase)
                } else {
                    let s = try await enclave.createDeviceKey(
                        requireCurrentBiometry: requireCurrentBiometry,
                        reason: "Protect Dern keys on this device"
                    )
                    staged = s
                    protection = .deviceKey(key: s.keyData)
                }

                let acct = try await operation(protection, listener)
                try staged?.commit()
                oauthController.dismissActiveSession()
                if let updated = try? sessionStore.update({
                    $0.requireCurrentBiometry = staged?.biometryCurrentSetOnly ?? false
                    $0.lastActiveAccountDid = acct.did
                }) {
                    sessionPolicy = updated
                }
                account = acct
                unlockMethod = passphrase != nil ? .passphrase : .deviceKey
                setupProgress = SetupProgressState()
                screen = .unlocked
                await loadUnlockedWorkspace(syncNetwork: true)
            } catch is CancellationError {
                await keepOrRollBack(staged)
                oauthController.dismissActiveSession()
                setupProgress = SetupProgressState()
            } catch {
                await keepOrRollBack(staged)
                oauthController.dismissActiveSession()
                setupProgress = SetupProgressState()
                errorMessage = DernBridge.message(of: error)
            }
            self.setupListener = nil
        }
    }

    /// Ends a failed use of a new device key. The call can fail after the
    /// keyring was sealed with that key, in a later step of a set-up. Then the
    /// key stays, or nothing opens the keyring again.
    private func keepOrRollBack(_ staged: StagedDeviceKey?) async {
        guard let staged else { return }
        if await client.keyringOpensWith(protection: .deviceKey(key: staged.keyData)) {
            do {
                try staged.commit()
            } catch {
                errorMessage = DernBridge.message(of: error)
            }
        } else {
            staged.rollback()
        }
    }

    public func approveJoinerPairingCode(_ approved: Bool) {
        setupProgress.awaitingApproval = false
        setupListener?.resolveApproval(approved)
    }

    public func cancelSetup() {
        setupListener?.resolveApproval(false)
        setupTask?.cancel()
        setupTask = nil
        oauthController.dismissActiveSession()
        setupProgress = SetupProgressState()
    }

    private func makeSetupListener() -> IOSSetupListener {
        IOSSetupListener(
            onOpenSignIn: { [weak self] url in
                Task { @MainActor in
                    guard let self else { return }
                    self.setupProgress.message = "Approve Dern in your browser..."
                    self.setupProgress.signInURL = url
                    self.openSignInPage(url)
                }
            },
            onShowTicket: { [weak self] ticket in
                Task { @MainActor in
                    guard let self else { return }
                    self.oauthController.dismissActiveSession()
                    self.setupProgress.signInURL = nil
                    self.setupProgress.ticket = ticket
                    self.setupProgress.message = "Scan this ticket on your enrolled device"
                }
            },
            onRequestApproval: { [weak self] code in
                Task { @MainActor in
                    guard let self else { return }
                    self.oauthController.dismissActiveSession()
                    self.setupProgress.pairingCode = code
                    self.setupProgress.awaitingApproval = true
                    self.setupProgress.message = "Verify pairing code matches"
                }
            }
        )
    }

    // MARK: - Unlock & Protection Switching

    public func unlockWithSecureEnclave() async {
        let lockGen = lockGeneration
        await performBusyAction {
            var rawKey = try await enclave.unwrapDeviceKey(reason: "Unlock Dern")
            defer {
                if !rawKey.isEmpty {
                    rawKey.resetBytes(in: 0..<rawKey.count)
                }
            }
            guard lockGen == lockGeneration else { return }
            let acct = try await client.unlock(protection: .deviceKey(key: rawKey))
            guard lockGen == lockGeneration else {
                Task { await client.lock() }
                return
            }
            account = acct
            lastActivityDate = Date()
            sessionStore.clearBackgrounded()
            screen = .unlocked
            await loadUnlockedWorkspace(syncNetwork: true)
        }
    }

    public func unlockWithPassphrase(_ passphrase: String) async {
        let lockGen = lockGeneration
        await performBusyAction {
            let acct = try await client.unlock(protection: .passphrase(passphrase: passphrase))
            guard lockGen == lockGeneration else {
                Task { await client.lock() }
                return
            }
            account = acct
            lastActivityDate = Date()
            sessionStore.clearBackgrounded()
            screen = .unlocked
            await loadUnlockedWorkspace(syncNetwork: true)
        }
    }

    /// Reseals the keyring with a new Secure Enclave key. The current unlock
    /// secret (a fresh Face ID / Touch ID unwrap, or `currentPassphrase`) must
    /// open the keyring first, so an unattended unlocked phone is not enough.
    public func switchToSecureEnclave(requireCurrentBiometry: Bool, currentPassphrase: String?) async {
        await performBusyAction {
            var appliedBiometryCurrentSet = false
            try await withReauthorizedProtection(
                passphrase: currentPassphrase,
                reason: "Confirm your identity before changing how Dern unlocks"
            ) { current in
                let staged = try await enclave.createDeviceKey(
                    requireCurrentBiometry: requireCurrentBiometry,
                    reason: "Protect Dern with Face ID / Touch ID"
                )
                do {
                    try await client.changeProtection(current: current, protection: .deviceKey(key: staged.keyData))
                    try staged.commit()
                    appliedBiometryCurrentSet = staged.biometryCurrentSetOnly
                } catch {
                    await keepOrRollBack(staged)
                    throw error
                }
            }
            unlockMethod = .deviceKey
            if let updated = try? sessionStore.update({ $0.requireCurrentBiometry = appliedBiometryCurrentSet }) {
                sessionPolicy = updated
            }
            noticeMessage = "Switched unlock method to Secure Enclave biometrics."
        }
    }

    /// Reseals the keyring with `passphrase`, after the current unlock secret
    /// (a fresh Face ID / Touch ID unwrap, or `currentPassphrase`) opens it.
    public func switchToPassphrase(_ passphrase: String, currentPassphrase: String?) async {
        await performBusyAction {
            try await withReauthorizedProtection(
                passphrase: currentPassphrase,
                reason: "Confirm your identity before changing how Dern unlocks"
            ) { current in
                try await client.changeProtection(current: current, protection: .passphrase(passphrase: passphrase))
            }
            enclave.deleteStoredKey()
            unlockMethod = .passphrase
            noticeMessage = "Switched unlock method to local passphrase."
        }
    }

    // MARK: - Unlocked Workspace Loading & Sync

    public func loadUnlockedWorkspace(syncNetwork: Bool) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        recordUserActivity()
        let acct = try? await client.account()
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let accts = (try? await client.listAccounts()) ?? []
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let anchor = try? await client.trustAnchor()
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let method = try? client.unlockMethod()
        let breachCheck = (try? await client.watchtowerBreachCheckEnabled()) ?? false
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        account = acct
        accounts = accts
        trustAnchor = anchor
        unlockMethod = method
        watchtowerBreachCheckEnabled = breachCheck

        if let cached = try? await client.cachedVaults() {
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            if !cached.isEmpty {
                vaults = cached
                if selectedVault == nil || !cached.contains(where: { $0.reference == selectedVault?.reference }) {
                    selectedVault = cached.first
                }
            }
        }
        await refreshOutboxAndConflicts()
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        await refreshAutofillAndPasskeyCaches()
        guard lockGen == lockGeneration, screen == .unlocked else { return }

        guard syncNetwork else { return }
        syncing = true
        defer { syncing = false }
        do {
            let fresh = try await client.vaults()
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            sessionExpired = false
            vaults = fresh
            if let active = selectedVault,
               let updated = fresh.first(where: { $0.reference == active.reference }) {
                selectedVault = updated
            } else if selectedVault == nil {
                selectedVault = fresh.first
            }
            if let activeVault = selectedVault {
                await loadVaultContents(activeVault)
                guard lockGen == lockGeneration, screen == .unlocked else { return }
            }
            await refreshAccountMetadata()
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            await refreshOutboxAndConflicts()
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            await refreshAutofillAndPasskeyCaches()
        } catch {
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            if DernBridge.isSessionExpired(error) {
                sessionExpired = true
            } else {
                errorMessage = DernBridge.message(of: error)
            }
        }
    }

    public func refreshAccountMetadata() async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        let fetchedAccounts = (try? await client.listAccounts()) ?? accounts
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let fetchedDevices = (try? await client.devices()) ?? devices
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let fetchedAnchor = (try? await client.trustAnchor()) ?? trustAnchor
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let fetchedHistory = (try? await client.generatorHistory(limit: 25)) ?? generatorHistory
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        accounts = fetchedAccounts
        devices = fetchedDevices
        trustAnchor = fetchedAnchor
        generatorHistory = fetchedHistory
    }

    public func refreshAutofillAndPasskeyCaches() async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        let logins = (try? await client.logins()) ?? []
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let passkeys = (try? await client.listPasskeys(vault: nil, rpId: nil)) ?? []
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        let totps = (try? await client.totpEntries()) ?? []
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        allLogins = logins
        allPasskeys = passkeys
        let stats = await CredentialIdentitySync.syncStore(
            logins: logins,
            passkeys: passkeys,
            totpEntries: totps
        )
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        if let updated = try? sessionStore.update({
            $0.lastCredentialSyncUnix = Date().timeIntervalSince1970
            $0.syncedPasswordCount = stats.passwordCount
            $0.syncedPasskeyCount = stats.passkeyCount
            $0.syncedTotpCount = stats.totpCount
        }) {
            sessionPolicy = updated
        }
    }

    public func selectVault(_ vault: VaultSummary) async {
        recordUserActivity()
        selectedVault = vault
        selectedItem = nil
        itemFilter = .active
        await loadVaultContents(vault)
    }

    public func syncSelectedVault(_ vault: VaultSummary) async {
        await performBusyAction {
            let updated = try await client.syncVault(vault: vault.reference)
            sessionExpired = false
            vaults = vaults.map { $0.reference == updated.reference ? updated : $0 }
            if selectedVault?.reference == updated.reference {
                selectedVault = updated
            }
            await loadVaultContents(updated)
            await refreshAutofillAndPasskeyCaches()
        }
    }

    public func loadVaultContents(_ vault: VaultSummary) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        do {
            let fetchedItems = try await client.items(vault: vault.reference)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            let fetchedArchived = (try? await client.archivedItems(vault: vault.reference)) ?? []
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            let fetchedTrashed = (try? await client.trashedItems(vault: vault.reference)) ?? []
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            let fetchedTypes = (try? await client.itemTypes(vault: vault.reference)) ?? []
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            items = fetchedItems
            archivedItems = fetchedArchived
            trashedItems = fetchedTrashed
            itemTypes = fetchedTypes
        } catch {
            if lockGen == lockGeneration, screen == .unlocked {
                errorMessage = DernBridge.message(of: error)
            }
        }
    }

    /// The item types defined in `vaultRef`, or `nil` when they cannot be
    /// read. The item detail view classifies fields with the types of the
    /// item's own vault, never with `itemTypes`, which belong to the selected
    /// vault and may differ for an item opened from search or a shared link.
    public func itemTypes(inVault vaultRef: String) async -> [ItemTypeInfo]? {
        try? await client.itemTypes(vault: vaultRef)
    }

    /// Shown when a PDS asks Dern to open a sign-in page that is not https.
    static let refusedSignInPageMessage =
        "Dern only opens secure (https) sign-in pages, and this server asked for one that is not. Sign-in was cancelled."

    /// Opens a PDS sign-in page in the browser sheet. A page `OAuthURLPolicy`
    /// refuses is never opened: Rust's loopback wait is cancelled at once,
    /// rather than left to time out, `onCancel` runs, and the user is told why.
    public func openSignInPage(_ url: String, onCancel: (@Sendable () -> Void)? = nil) {
        guard oauthController.openAuthSession(urlString: url, onCancel: onCancel) else {
            client.cancelPendingOauth()
            errorMessage = Self.refusedSignInPageMessage
            return
        }
    }

    public func searchAll(query: String) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        recordUserActivity()
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else {
            searchHits = nil
            return
        }
        let hits = try? await client.searchItems(query: q)
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        searchHits = hits
    }

    // MARK: - Item CRUD, History & Attachments

    /// Counts `openItem` calls so a slow or failed load never leaves another
    /// item on screen under this one's vault.
    @ObservationIgnored private var openItemGeneration = 0

    public func openItem(vaultRef: String, itemId: String) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        openItemGeneration += 1
        let generation = openItemGeneration
        // Clear the selection so a previous item (perhaps from another vault)
        // is never shown, or edited and saved, under this vault while the load
        // runs or after it fails.
        selectedItem = nil
        openedItem = (vaultRef, itemId)
        await performBusyAction {
            if let v = vaults.first(where: { $0.reference == vaultRef }) {
                selectedVault = v
            }
            let detail = try await client.item(vault: vaultRef, name: itemId)
            guard lockGen == lockGeneration, screen == .unlocked, generation == openItemGeneration else { return }
            selectedItem = detail
        }
    }

    /// The selected item, if it was opened as `itemId` in `vaultRef`. Names
    /// can repeat, so they never decide which item a screen shows.
    public func openedDetail(itemId: String, in vaultRef: String) -> ItemDetail? {
        guard let openedItem, openedItem == (vaultRef, itemId) else { return nil }
        return selectedItem
    }

    /// What finds `detail` in `vault`: its id, or its link's id when it is
    /// shared from another vault.
    public func itemId(of detail: ItemDetail, in vault: VaultSummary) -> String {
        if detail.vault != vault.reference, let openedItem, openedItem.vault == vault.reference {
            return openedItem.itemId
        }
        return detail.itemId
    }

    public func saveRichItem(vault: VaultSummary, edited: ItemDetail?, input: RichItemInput) async -> Bool {
        recordUserActivity()
        busy = true
        defer { busy = false }
        do {
            // An edit, a rename included, changes the item in place, so its
            // history, attachments and passkey private keys are kept. An item
            // that changed since it was opened is refused, not overwritten.
            let saved: ItemDetail
            if let edited {
                saved = try await client.updateRichItem(vault: edited.vault, itemId: edited.itemId, version: edited.version, input: input)
            } else {
                saved = try await client.putRichItem(vault: vault.reference, input: input)
                openedItem = (saved.vault, saved.itemId)
            }
            selectedItem = saved
            await loadVaultContents(vault)
            await refreshAutofillAndPasskeyCaches()
            noticeMessage = "Saved \"\(saved.name)\""
            return true
        } catch {
            if DernBridge.isOfflineNetworkError(error) {
                do {
                    _ = try await client.queueOfflineWrite(
                        vault: edited?.vault ?? vault.reference,
                        itemId: edited?.itemId,
                        itemVersion: edited?.version,
                        opKind: "save",
                        item: input
                    )
                    await refreshOutboxAndConflicts()
                    noticeMessage = "Offline: queued \"\(input.name)\" in Outbox."
                    return true
                } catch let queueErr {
                    errorMessage = DernBridge.message(of: queueErr)
                    return false
                }
            }
            handleError(error)
            return false
        }
    }

    public func toggleFavorite(vault: VaultSummary, detail: ItemDetail) async {
        await performBusyAction {
            let next = !detail.favorite
            let idOrName = detail.itemId.isEmpty ? detail.name : detail.itemId
            try await client.setItemFavorite(vault: vault.reference, nameOrId: idOrName, favorite: next)
            selectedItem = try await client.item(vault: vault.reference, name: idOrName)
            await loadVaultContents(vault)
        }
    }

    public func toggleArchived(vault: VaultSummary, detail: ItemDetail) async {
        await performBusyAction {
            let next = !detail.archived
            let idOrName = detail.itemId.isEmpty ? detail.name : detail.itemId
            try await client.setItemArchived(vault: vault.reference, nameOrId: idOrName, archived: next)
            selectedItem = try await client.item(vault: vault.reference, name: idOrName)
            await loadVaultContents(vault)
            noticeMessage = next ? "Moved to Archive" : "Restored from Archive"
        }
    }

    public func trashOrUnlinkItem(vault: VaultSummary, detail: ItemDetail) async {
        await performBusyAction {
            if detail.vault != vault.reference {
                try await client.deleteItem(vault: vault.reference, nameOrId: itemId(of: detail, in: vault))
                selectedItem = nil
                await loadVaultContents(vault)
                await refreshAutofillAndPasskeyCaches()
                noticeMessage = "Removed shared item link"
                return
            }
            let idOrName = detail.itemId.isEmpty ? detail.name : detail.itemId
            do {
                try await client.trashItem(vault: vault.reference, nameOrId: idOrName)
                selectedItem = nil
                await loadVaultContents(vault)
                await refreshAutofillAndPasskeyCaches()
                noticeMessage = "Moved to Trash"
            } catch {
                if DernBridge.isOfflineNetworkError(error) {
                    _ = try await client.queueOfflineWrite(
                        vault: vault.reference,
                        itemId: idOrName,
                        itemVersion: nil,
                        opKind: "trash",
                        item: nil
                    )
                    await refreshOutboxAndConflicts()
                    selectedItem = nil
                    noticeMessage = "Offline: queued move to Trash in Outbox."
                } else {
                    throw error
                }
            }
        }
    }

    public func loadTrashAndArchive() async {
        await performBusyAction {
            allTrashedItems = try await client.allTrashedItems()
            allArchivedItems = try await client.allArchivedItems()
        }
    }

    public func restoreTrashedItem(vaultRef: String, itemId: String) async {
        await performBusyAction {
            try await client.restoreTrashedItem(vault: vaultRef, nameOrId: itemId)
            allTrashedItems = try await client.allTrashedItems()
            if let v = selectedVault, v.reference == vaultRef {
                await loadVaultContents(v)
            }
            await refreshAutofillAndPasskeyCaches()
            noticeMessage = "Restored from Trash"
        }
    }

    public func purgeTrashedItem(vaultRef: String, itemId: String) async {
        await performBusyAction {
            try await client.purgeTrashedItem(vault: vaultRef, nameOrId: itemId)
            allTrashedItems = try await client.allTrashedItems()
            if let v = selectedVault, v.reference == vaultRef {
                await loadVaultContents(v)
            }
            await refreshAutofillAndPasskeyCaches()
            noticeMessage = "Permanently deleted"
        }
    }

    public func loadItemHistory(vaultRef: String, name: String) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            let versions = try await client.itemHistory(vault: vaultRef, nameOrId: name)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            itemHistory = versions
            if versions.count >= 2 {
                let diff = try await client.itemVersionDiff(
                    vault: vaultRef,
                    nameOrId: name,
                    fromVersion: versions[1].version,
                    toVersion: versions[0].version
                )
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                itemDiff = diff
            } else {
                itemDiff = []
            }
        }
    }

    public func loadVersionDiff(vaultRef: String, name: String, from: UInt64, to: UInt64) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            let diff = try await client.itemVersionDiff(
                vault: vaultRef,
                nameOrId: name,
                fromVersion: from,
                toVersion: to
            )
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            itemDiff = diff
        }
    }

    public func restoreItemVersion(vault: VaultSummary, name: String, version: UInt64) async {
        await performBusyAction {
            let restored = try await client.restoreItemVersion(vault: vault.reference, nameOrId: name, version: version)
            selectedItem = restored
            await loadVaultContents(vault)
            await refreshAutofillAndPasskeyCaches()
            noticeMessage = "Restored v\(version)"
        }
    }

    public func uploadAttachment(vaultRef: String, nameOrId: String, filename: String, mimeType: String, data: Data) async {
        await performBusyAction {
            _ = try await client.uploadAttachment(
                vault: vaultRef,
                nameOrId: nameOrId,
                filename: filename,
                mimeType: mimeType,
                data: data
            )
            selectedItem = try await client.item(vault: vaultRef, name: nameOrId)
            noticeMessage = "Attached \(filename)"
        }
    }

    public func downloadAttachment(vaultRef: String, nameOrId: String, blobId: String) async -> Data? {
        busy = true
        defer { busy = false }
        do {
            return try await client.downloadAttachment(vault: vaultRef, nameOrId: nameOrId, blobId: blobId)
        } catch {
            handleError(error)
            return nil
        }
    }

    public func deleteAttachment(vaultRef: String, nameOrId: String, blobId: String) async {
        await performBusyAction {
            try await client.deleteAttachment(vault: vaultRef, nameOrId: nameOrId, blobId: blobId)
            selectedItem = try await client.item(vault: vaultRef, name: nameOrId)
            noticeMessage = "Attachment removed"
        }
    }

    // MARK: - Vaults, Sharing & Out-of-Band Fingerprint Verification

    public func createVault(name: String, personal: Bool) async {
        await performBusyAction {
            let created = try await client.createVault(name: name, personal: personal)
            vaults = try await client.vaults()
            selectedVault = created
            await loadVaultContents(created)
            noticeMessage = "Created vault \"\(created.name)\""
        }
    }

    public func loadMembers(vault: VaultSummary) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            let loaded = try await client.members(vault: vault.reference)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            members = loaded
        }
    }

    public func startJoinVault(reference: String) async {
        await performBusyAction {
            let clean = reference.trimmingCharacters(in: .whitespacesAndNewlines)
            let owner = try await client.checkVaultOwner(reference: clean)
            if owner.confirmed {
                let joined = try await client.joinVault(reference: clean, fingerprint: owner.fingerprint)
                vaults = try await client.vaults()
                selectedVault = joined
                await loadVaultContents(joined)
                await refreshAutofillAndPasskeyCaches()
                noticeMessage = "Joined \"\(joined.name)\""
            } else {
                sharingPrompt = .compareAccount(
                    check: owner,
                    joining: true,
                    reference: clean,
                    vaultRef: nil,
                    role: nil,
                    nameOrId: nil,
                    expiresIn: nil
                )
            }
        }
    }

    public func startShareVault(
        vault: VaultSummary,
        accountHandleOrDid: String,
        role: String,
        expiresIn: UInt64?,
        reauthPassphrase: String? = nil
    ) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            let check = try await client.checkAccount(account: accountHandleOrDid.trimmingCharacters(in: .whitespacesAndNewlines))
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            if check.confirmed {
                let invite = try await shareVaultAuthorized(
                    vaultRef: vault.reference,
                    did: check.did,
                    role: role,
                    expiresIn: expiresIn,
                    passphrase: reauthPassphrase
                )
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                let loadedMembers = try await client.members(vault: vault.reference)
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                members = loadedMembers
                sharingPrompt = .showInvite(invite: invite, did: check.did)
            } else {
                sharingPrompt = .compareAccount(
                    check: check,
                    joining: false,
                    reference: nil,
                    vaultRef: vault.reference,
                    role: role,
                    nameOrId: nil,
                    expiresIn: expiresIn
                )
            }
        }
    }

    public func startShareItem(
        vault: VaultSummary,
        nameOrId: String,
        accountHandleOrDid: String,
        role: String,
        expiresIn: UInt64?,
        reauthPassphrase: String? = nil
    ) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            let check = try await client.checkAccount(account: accountHandleOrDid.trimmingCharacters(in: .whitespacesAndNewlines))
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            if check.confirmed {
                let invite = try await shareItemAuthorized(
                    vaultRef: vault.reference,
                    name: nameOrId,
                    did: check.did,
                    role: role,
                    expiresIn: expiresIn,
                    passphrase: reauthPassphrase
                )
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                let loadedVaults = try await client.vaults()
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                vaults = loadedVaults
                sharingPrompt = .showInvite(invite: invite, did: check.did)
            } else {
                sharingPrompt = .compareAccount(
                    check: check,
                    joining: false,
                    reference: nil,
                    vaultRef: vault.reference,
                    role: role,
                    nameOrId: nameOrId,
                    expiresIn: expiresIn
                )
            }
        }
    }

    public func confirmSharingFingerprintMatch(_ prompt: SharingPromptState, reauthPassphrase: String? = nil) async {
        guard case let .compareAccount(check, joining, reference, vaultRef, role, nameOrId, expiresIn) = prompt else {
            return
        }
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        sharingPrompt = nil
        await performBusyAction {
            if joining, let reference {
                let joined = try await client.joinVault(reference: reference, fingerprint: check.fingerprint)
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                vaults = try await client.vaults()
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                selectedVault = joined
                await loadVaultContents(joined)
                await refreshAutofillAndPasskeyCaches()
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                noticeMessage = "Joined \"\(joined.name)\""
                return
            }
            try await confirmAccountAuthorized(did: check.did, fingerprint: check.fingerprint, passphrase: reauthPassphrase)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            if let vaultRef, let role {
                if let nameOrId {
                    let invite = try await shareItemAuthorized(
                        vaultRef: vaultRef,
                        name: nameOrId,
                        did: check.did,
                        role: role,
                        expiresIn: expiresIn,
                        passphrase: reauthPassphrase
                    )
                    guard lockGen == lockGeneration, screen == .unlocked else { return }
                    vaults = try await client.vaults()
                    guard lockGen == lockGeneration, screen == .unlocked else { return }
                    sharingPrompt = .showInvite(invite: invite, did: check.did)
                } else {
                    let invite = try await shareVaultAuthorized(
                        vaultRef: vaultRef,
                        did: check.did,
                        role: role,
                        expiresIn: expiresIn,
                        passphrase: reauthPassphrase
                    )
                    guard lockGen == lockGeneration, screen == .unlocked else { return }
                    members = try await client.members(vault: vaultRef)
                    guard lockGen == lockGeneration, screen == .unlocked else { return }
                    sharingPrompt = .showInvite(invite: invite, did: check.did)
                }
            }
        }
    }

    public func removeMember(vault: VaultSummary, did: String) async {
        await performBusyAction {
            _ = try await client.unshareVault(vault: vault.reference, did: did)
            members = try await client.members(vault: vault.reference)
            noticeMessage = "Removed member and rotated vault key"
        }
    }

    public func rotateVaultKey(vault: VaultSummary) async {
        await performBusyAction {
            let epoch = try await client.rotateVault(vault: vault.reference)
            members = try await client.members(vault: vault.reference)
            noticeMessage = "Rotated vault to epoch \(epoch)"
        }
    }

    public func sweepExpiredMembers(vault: VaultSummary) async {
        await performBusyAction {
            let removed = try await client.sweepVault(vault: vault.reference)
            members = try await client.members(vault: vault.reference)
            noticeMessage = removed.isEmpty ? "No expired grants found" : "Removed \(removed.count) expired member(s)"
        }
    }

    // MARK: - Devices, Accounts & Reauthorization

    public func switchAccount(did: String) async {
        await performBusyAction {
            account = try await client.switchAccount(did: did)
            recoveryPasskeys = nil
            testedRecoveryHandle = nil
            if let updated = try? sessionStore.update({ $0.lastActiveAccountDid = did }) {
                sessionPolicy = updated
            }
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = "Switched account"
        }
    }

    public func reauthorizeSession() {
        reauthTask?.cancel()
        errorMessage = nil
        busy = true
        let listener = IOSSignInListener { [weak self] url in
            Task { @MainActor in
                self?.openSignInPage(url)
            }
        }
        reauthTask = Task {
            do {
                try await client.reauthorize(listener: listener)
                oauthController.dismissActiveSession()
                sessionExpired = false
                await loadUnlockedWorkspace(syncNetwork: true)
                noticeMessage = "Session refreshed"
            } catch is CancellationError {
                oauthController.dismissActiveSession()
            } catch {
                oauthController.dismissActiveSession()
                errorMessage = DernBridge.message(of: error)
            }
            busy = false
            reauthTask = nil
        }
    }

    public func startAddDevice(ticket: String?) {
        addDeviceTask?.cancel()
        addDeviceState = AddDeviceProgressState(running: true)
        let listener = IOSSponsorListener(
            onShowTicket: { [weak self] shown in
                Task { @MainActor in
                    self?.addDeviceState.ticket = shown
                }
            },
            onRequestApproval: { [weak self] name, kind, code in
                Task { @MainActor in
                    self?.addDeviceState.peerName = name
                    self?.addDeviceState.peerKind = kind
                    self?.addDeviceState.pairingCode = code
                }
            }
        )
        self.sponsorListener = listener
        addDeviceTask = Task {
            do {
                let added = try await client.addDevice(ticket: ticket, listener: listener)
                addDeviceState = AddDeviceProgressState(running: false, addedDevice: added)
                devices = (try? await client.devices()) ?? devices
            } catch is CancellationError {
                addDeviceState = AddDeviceProgressState()
            } catch {
                addDeviceState = AddDeviceProgressState()
                errorMessage = DernBridge.message(of: error)
            }
            self.sponsorListener = nil
        }
    }

    public func approveAddDevice(_ approved: Bool) {
        addDeviceState.pairingCode = nil
        sponsorListener?.resolveApproval(approved)
    }

    public func cancelAddDevice() {
        sponsorListener?.resolveApproval(false)
        addDeviceTask?.cancel()
        addDeviceTask = nil
        addDeviceState = AddDeviceProgressState()
    }

    public func previewRevokeDevice(deviceId: String) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        revokePreview = nil
        await performBusyAction {
            let preview = try await client.previewRevokeDevice(deviceId: deviceId)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            revokePreview = preview
        }
    }

    public func revokeWithPasskey(deviceId: String) async {
        await performBusyAction {
            let res = try await client.revokeDeviceWithPasskey(
                deviceId: deviceId, settings: AccountRecovery.settings("Device"), provider: AccountRecovery())
            lastRevokeResult = res
            revokePreview = nil
            devices = try await client.devices()
            noticeMessage = "Revoked device & rotated \(res.rotatedVaults.count) vault(s)"
        }
    }

    func loadRecoveryPasskeys() async {
        await performBusyAction {
            recoveryPasskeys = nil
            testedRecoveryHandle = nil
            recoveryPasskeys = try await client.recoveryPasskeys()
        }
    }

    func managePasskey(_ action: RecoveryAction, revision: String, target: String?) async {
        guard !busy else { return }
        await performBusyAction {
            testedRecoveryHandle = nil
            do {
                let outcome = try await client.manageRecoveryPasskey(
                    action: action, revision: revision, target: target,
                    settings: AccountRecovery.settings("Device"), provider: AccountRecovery())
                if action == .test {
                    testedRecoveryHandle = outcome.handle
                    return
                }
                if target != nil {
                    await loadUnlockedWorkspace(syncNetwork: true)
                }
                recoveryPasskeys = try await client.recoveryPasskeys()
                noticeMessage = target == nil ? "Passkey added. Test it on another device."
                    : Self.recoveryUpdatedNotice(failedVaults: outcome.failedVaults)
            } catch {
                if action != .test {
                    recoveryPasskeys = nil
                    trustAnchor = try? await client.trustAnchor()
                    noticeMessage = "Change unconfirmed. Keep all passkeys and check account and vault access."
                }
                throw error
            }
        }
    }

    public func replaceRecoveryCredentials(count: UInt8) async {
        recoveryPasskeys = nil
        testedRecoveryHandle = nil
        await performBusyAction {
            let failedVaults: [String]
            do {
                failedVaults = try await client.replacePasskeys(count: count, settings: AccountRecovery.settings("Device"), provider: AccountRecovery())
            } catch {
                trustAnchor = try? await client.trustAnchor()
                throw error
            }
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = failedVaults.isEmpty
                ? "Recovery credentials replaced and owned vault keys rotated."
                : Self.recoveryUpdatedNotice(failedVaults: failedVaults)
        }
    }

    /// The recovery change has taken effect even when some owned vaults
    /// could not be rotated, so name those rather than report a failure.
    static func recoveryUpdatedNotice(failedVaults: [String]) -> String {
        if failedVaults.isEmpty {
            return "Recovery updated. Save the new fingerprint independently."
        }
        return "Recovery updated. Save the new fingerprint independently. "
            + "These vaults still need a key rotation: "
            + failedVaults.joined(separator: "; ")
    }

    // MARK: - Outbox & Conflicts

    public func refreshOutboxAndConflicts() async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        let writes = (try? await client.pendingWrites(vault: nil)) ?? []
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        var all: [VaultConflictEntry] = []
        let snapshotVaults = vaults
        for v in snapshotVaults {
            if let entries = try? await client.vaultConflicts(vault: v.reference) {
                guard lockGen == lockGeneration, screen == .unlocked else { return }
                all.append(contentsOf: entries)
            }
        }
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        pendingWrites = writes
        vaultConflicts = all
    }

    public func flushOutbox() async {
        await performBusyAction {
            let summary = try await client.flushOutbox(vault: nil)
            outboxFlush = summary
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = "Synced \(summary.syncedCount), conflicts \(summary.conflictCount), deferred \(summary.deferredCount)"
        }
    }

    public func dropPendingWrite(writeId: String) async {
        await performBusyAction {
            try await client.dropPendingWrite(writeId: writeId)
            await refreshOutboxAndConflicts()
        }
    }

    public func resolveOutboxConflict(writeId: String, keepLocal: Bool) async {
        await performBusyAction {
            try await client.resolveOutboxConflict(writeId: writeId, keepLocal: keepLocal)
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = keepLocal ? "Applied your local edit" : "Kept remote version"
        }
    }

    public func resolveVaultConflict(vault: String, itemId: String, branchDigestHex: String) async {
        await performBusyAction {
            try await client.resolveVaultConflict(vault: vault, itemId: itemId, branchDigestHex: branchDigestHex)
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = "Resolved concurrent edit conflict"
        }
    }

    // MARK: - Watchtower & Unified Generator

    public func refreshWatchtowerPolicy() async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        if let enabled = try? await client.watchtowerBreachCheckEnabled() {
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            watchtowerBreachCheckEnabled = enabled
        }
    }

    public func setWatchtowerBreachCheckEnabled(_ enabled: Bool) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            try await client.setWatchtowerBreachCheckEnabled(enabled: enabled)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            watchtowerBreachCheckEnabled = enabled
        }
    }

    public func runWatchtower(includeArchived: Bool) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            let report = try await client.runWatchtowerAudit(includeArchived: includeArchived)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            watchtowerReport = report
        }
    }

    public func toggleWatchtowerDismissal(
        dismissalId: String,
        dismiss: Bool,
        includeArchived: Bool
    ) async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        await performBusyAction {
            try await client.dismissWatchtowerAlert(dismissalId: dismissalId, dismiss: dismiss)
            let report = try await client.runWatchtowerAudit(includeArchived: includeArchived)
            guard lockGen == lockGeneration, screen == .unlocked else { return }
            watchtowerReport = report
        }
    }

    public func generateSecret(params: GeneratorParams, domain: String?, recordInHistory: Bool) async -> GeneratedSecretInfo? {
        let lockGen = lockGeneration
        do {
            let res = try await client.generateSecret(params: params, domain: domain, recordInHistory: recordInHistory)
            guard lockGen == lockGeneration, screen == .unlocked else { return nil }
            if recordInHistory {
                let hist = (try? await client.generatorHistory(limit: 25)) ?? generatorHistory
                guard lockGen == lockGeneration, screen == .unlocked else { return nil }
                generatorHistory = hist
            }
            return res
        } catch {
            if lockGen == lockGeneration {
                handleError(error)
            }
            return nil
        }
    }

    public func loadGeneratorHistory() async {
        let lockGen = lockGeneration
        guard screen == .unlocked else { return }
        let hist = (try? await client.generatorHistory(limit: 25)) ?? []
        guard lockGen == lockGeneration, screen == .unlocked else { return }
        generatorHistory = hist
    }

    public func clearGeneratorHistory() async {
        await performBusyAction {
            try await client.clearGeneratorHistory()
            generatorHistory = []
        }
    }

    // MARK: - Import, .dern-backup & Re-Auth Plaintext Export

    public func inspectBackupHeader(bytes: Data) -> DernBackupHeaderInfo? {
        do {
            return try inspectDernBackup(backupBytes: bytes)
        } catch {
            errorMessage = DernBridge.message(of: error)
            return nil
        }
    }

    public func previewImport(
        data: Data,
        source: ImportSourceFormat,
        password: String?,
        keyfileBytes: Data?,
        defaultVaultName: String?,
        destinations: [ImportDestinationChoice] = []
    ) async {
        importApplyResult = nil
        await performBusyAction {
            importPreview = try await client.previewImport(
                data: data,
                source: source,
                password: password,
                keyfileBytes: keyfileBytes,
                defaultVaultName: defaultVaultName,
                destinations: destinations
            )
        }
    }

    public func applyImport(
        data: Data,
        source: ImportSourceFormat,
        password: String?,
        keyfileBytes: Data?,
        defaultVaultName: String?,
        duplicatePolicy: ImportDuplicatePolicy,
        sharedNewVaults: Bool,
        continueOnItemError: Bool,
        destinations: [ImportDestinationChoice] = []
    ) async {
        await performBusyAction {
            let res = try await client.applyImport(
                data: data,
                source: source,
                password: password,
                keyfileBytes: keyfileBytes,
                defaultVaultName: defaultVaultName,
                duplicatePolicy: duplicatePolicy,
                sharedNewVaults: sharedNewVaults,
                continueOnItemError: continueOnItemError,
                destinations: destinations
            )
            importApplyResult = res
            importPreview = nil
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = "Imported \(res.writtenItems) item(s)"
        }
    }

    /// Requires a fresh Secure Enclave unwrap or the current passphrase
    /// before exporting: whoever asks also chooses the backup's password.
    public func exportDernBackup(password: String, passphrase: String? = nil) async -> DernBackupExport? {
        recordUserActivity()
        busy = true
        defer { busy = false }
        do {
            return try await withReauthorizedProtection(
                passphrase: passphrase,
                reason: "Confirm your identity before exporting an encrypted backup"
            ) { protection in
                try await client.exportDernBackup(protection: protection, backupPassword: password)
            }
        } catch {
            handleError(error)
            return nil
        }
    }

    public func restoreDernBackup(
        bytes: Data,
        password: String,
        duplicatePolicy: ImportDuplicatePolicy,
        sharedNewVaults: Bool,
        continueOnItemError: Bool
    ) async {
        await performBusyAction {
            let res = try await client.restoreDernBackup(
                backupBytes: bytes,
                backupPassword: password,
                duplicatePolicy: duplicatePolicy,
                sharedNewVaults: sharedNewVaults,
                continueOnItemError: continueOnItemError
            )
            importApplyResult = res
            await loadUnlockedWorkspace(syncNetwork: true)
            noticeMessage = "Restored \(res.writtenItems) item(s) from backup"
        }
    }

    private func verifyPassphraseReauth(scope: ReauthScope, passphrase: String) async throws -> ReauthTicket {
        let challenge = try await client.beginReauth(scope: scope, acknowledgedRisk: false)
        return try await client.completeReauth(
            nonce: challenge.nonce,
            proof: .passphrase(passphrase: passphrase)
        )
    }

    private func confirmAccountAuthorized(did: String, fingerprint: String, passphrase: String?) async throws {
        let method = unlockMethod ?? (try? client.unlockMethod())
        if method == .passphrase {
            guard let passphrase, !passphrase.isEmpty else {
                throw SecureEnclaveError.userVerificationFailed(
                    "Enter your local unlock passphrase to confirm this account."
                )
            }
            let ticket = try await verifyPassphraseReauth(scope: .confirmAccount, passphrase: passphrase)
            try await client.confirmAccountWithReauth(did: did, fingerprint: fingerprint, reauth: ticket)
            return
        }
        try await withReauthorizedProtection(
            passphrase: passphrase,
            reason: "Confirm your identity before trusting this account"
        ) { _ in
            try await client.confirmAccount(did: did, fingerprint: fingerprint)
        }
    }

    private func shareVaultAuthorized(
        vaultRef: String,
        did: String,
        role: String,
        expiresIn: UInt64?,
        passphrase: String?
    ) async throws -> ShareInvite {
        if role.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "owner" {
            let method = unlockMethod ?? (try? client.unlockMethod())
            if method == .passphrase {
                guard let passphrase, !passphrase.isEmpty else {
                    throw SecureEnclaveError.userVerificationFailed(
                        "Enter your local unlock passphrase to grant owner permissions."
                    )
                }
                let ticket = try await verifyPassphraseReauth(scope: .grantOwner, passphrase: passphrase)
                return try await client.shareVaultWithReauth(
                    vault: vaultRef,
                    did: did,
                    role: role,
                    expiresIn: expiresIn,
                    reauth: ticket
                )
            }
            return try await withReauthorizedProtection(
                passphrase: passphrase,
                reason: "Confirm your identity before granting owner permissions"
            ) { _ in
                try await client.shareVault(vault: vaultRef, did: did, role: role, expiresIn: expiresIn)
            }
        }
        return try await client.shareVault(vault: vaultRef, did: did, role: role, expiresIn: expiresIn)
    }

    private func shareItemAuthorized(
        vaultRef: String,
        name: String,
        did: String,
        role: String,
        expiresIn: UInt64?,
        passphrase: String?
    ) async throws -> ShareInvite {
        if role.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "owner" {
            let method = unlockMethod ?? (try? client.unlockMethod())
            if method == .passphrase {
                guard let passphrase, !passphrase.isEmpty else {
                    throw SecureEnclaveError.userVerificationFailed(
                        "Enter your local unlock passphrase to grant owner permissions."
                    )
                }
                let ticket = try await verifyPassphraseReauth(scope: .grantOwner, passphrase: passphrase)
                return try await client.shareItemWithReauth(
                    vault: vaultRef,
                    name: name,
                    did: did,
                    role: role,
                    expiresIn: expiresIn,
                    reauth: ticket
                )
            }
            return try await withReauthorizedProtection(
                passphrase: passphrase,
                reason: "Confirm your identity before granting owner permissions"
            ) { _ in
                try await client.shareItem(vault: vaultRef, name: name, did: did, role: role, expiresIn: expiresIn)
            }
        }
        return try await client.shareItem(vault: vaultRef, name: name, did: did, role: role, expiresIn: expiresIn)
    }

    /// Re-verifies local keyring credentials (`SecureEnclaveVault` unwrap for
    /// `.deviceKey` or user-supplied unlock passphrase for `.passphrase`), then
    /// runs `body` with a real `Protection` value (zeroing device key bytes on exit).
    private func withReauthorizedProtection<T: Sendable>(
        passphrase: String?,
        reason: String,
        _ body: (Protection) async throws -> T
    ) async throws -> T {
        let method = unlockMethod ?? (try? client.unlockMethod())
        if method == .deviceKey {
            var rawKey = try await enclave.unwrapDeviceKey(reason: reason)
            defer {
                if !rawKey.isEmpty {
                    rawKey.resetBytes(in: 0..<rawKey.count)
                }
            }
            return try await body(.deviceKey(key: rawKey))
        }
        guard let passphrase, !passphrase.isEmpty else {
            throw SecureEnclaveError.userVerificationFailed(
                "Enter your local unlock passphrase to confirm."
            )
        }
        return try await body(.passphrase(passphrase: passphrase))
    }

    /// Requires a fresh local biometric/Secure Enclave unwrap or passphrase
    /// verification immediately before generating an unencrypted plaintext export.
    /// A CSV export neutralises spreadsheet formulas unless `exactCsv` is set.
    public func exportPlaintextAfterReauth(
        format: String,
        passphrase: String? = nil,
        acknowledgedRisk: Bool,
        exactCsv: Bool = false
    ) async -> PlaintextExportResult? {
        guard acknowledgedRisk else {
            errorMessage = "Acknowledge the unencrypted export warning first."
            return nil
        }
        recordUserActivity()
        busy = true
        defer { busy = false }
        do {
            return try await withReauthorizedProtection(
                passphrase: passphrase,
                reason: "Confirm your identity before exporting unencrypted vault items"
            ) { protection in
                try await client.exportPlaintextReauth(
                    format: format,
                    protection: protection,
                    acknowledgedRisk: acknowledgedRisk,
                    exactCsv: exactCsv
                )
            }
        } catch {
            handleError(error)
            return nil
        }
    }

    /// Requires a fresh local biometric/Secure Enclave unwrap or passphrase
    /// verification immediately before exporting passkeys in FIDO CXF JSON.
    public func exportPasskeysCxfAfterReauth(
        vault: String? = nil,
        passphrase: String? = nil,
        acknowledgedRisk: Bool
    ) async -> String? {
        guard acknowledgedRisk else {
            errorMessage = "Acknowledge the passkey credential export warning first."
            return nil
        }
        recordUserActivity()
        busy = true
        defer { busy = false }
        do {
            return try await withReauthorizedProtection(
                passphrase: passphrase,
                reason: "Confirm your identity before exporting passkey credentials"
            ) { protection in
                try await client.exportPasskeysCxf(
                    vault: vault,
                    protection: protection,
                    acknowledgedRisk: acknowledgedRisk
                )
            }
        } catch {
            handleError(error)
            return nil
        }
    }

    // MARK: - PDS Purge & Account Reset

    /// Inventories all Dern records and spaces on the active account's PDS
    /// without modifying or deleting anything.
    public func previewPurgePds() async {
        pdsPurgeTask?.cancel()
        pdsPurgePreview = nil
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = nil
        pdsPurgeLoading = true
        errorMessage = nil
        recordUserActivity()
        busy = true
        defer {
            pdsPurgeLoading = false
            busy = false
        }
        do {
            pdsPurgePreview = try await client.previewPurgePds()
        } catch is CancellationError {
            // Ignored cleanly.
        } catch {
            handleError(error)
        }
    }

    /// Permanently deletes all Dern data on the active account's PDS after
    /// verifying `confirmDid` and a fresh Secure Enclave unwrap or
    /// `passphrase`, revokes its session, and resets local state.
    public func purgePdsAndReset(confirmDid: String, passphrase: String? = nil) async {
        let trimmed = confirmDid.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            errorMessage = "Type your account DID to confirm PDS deletion."
            return
        }
        pdsPurgeTask?.cancel()
        errorMessage = nil
        recordUserActivity()
        busy = true
        defer { busy = false }
        do {
            let summary = try await withReauthorizedProtection(
                passphrase: passphrase,
                reason: "Confirm your identity before deleting your Dern data"
            ) { protection in
                try await client.purgePdsAndReset(confirmDid: trimmed, protection: protection, wipeLocal: true)
            }
            await completeLocalResetAfterPurge(summary: summary)
        } catch is CancellationError {
            // Ignored cleanly.
        } catch {
            handleError(error)
        }
    }

    /// Runs fresh OAuth sign-in for `handle` without requiring a local keyring
    /// and inventories existing Dern PDS records and spaces.
    public func previewPurgePdsWithSignIn(handle: String) {
        let trimmed = handle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            errorMessage = "Enter a handle or DID"
            return
        }
        pdsPurgeTask?.cancel()
        pdsPurgePreview = nil
        pdsPurgeFromSignIn = true
        pdsPurgeHandle = trimmed
        pdsPurgeLoading = true
        errorMessage = nil
        pdsResetBanner = nil
        busy = true

        let listener = IOSSignInListener { [weak self] url in
            Task { @MainActor in
                self?.openSignInPage(url) {
                    Task { @MainActor in
                        self?.cancelPdsPurgeSignIn()
                    }
                }
            }
        }
        pdsPurgeTask = Task {
            defer {
                oauthController.dismissActiveSession()
                pdsPurgeLoading = false
                busy = false
                pdsPurgeTask = nil
            }
            do {
                let summary = try await client.previewPurgePdsWithSignIn(
                    handle: trimmed,
                    listener: listener
                )
                pdsPurgePreview = summary
            } catch is CancellationError {
                // Ignored cleanly.
            } catch {
                pdsPurgeHandle = nil
                pdsPurgeFromSignIn = false
                errorMessage = DernBridge.message(of: error)
            }
        }
    }

    /// Runs fresh OAuth sign-in for `pdsPurgeHandle`, verifies `confirmDid`,
    /// permanently deletes all Dern PDS data, and resets uninitialized local state.
    public func purgePdsWithSignIn(confirmDid: String) {
        let trimmedDid = confirmDid.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let handle = pdsPurgeHandle?.trimmingCharacters(in: .whitespacesAndNewlines),
              !handle.isEmpty else {
            errorMessage = "Enter a handle or DID first"
            return
        }
        guard !trimmedDid.isEmpty else {
            errorMessage = "Type the account DID to confirm PDS deletion."
            return
        }
        pdsPurgeTask?.cancel()
        errorMessage = nil
        busy = true

        let listener = IOSSignInListener { [weak self] url in
            Task { @MainActor in
                self?.openSignInPage(url) {
                    Task { @MainActor in
                        self?.cancelPdsPurgeSignIn()
                    }
                }
            }
        }
        pdsPurgeTask = Task {
            defer {
                oauthController.dismissActiveSession()
                busy = false
                pdsPurgeTask = nil
            }
            do {
                let summary = try await client.purgePdsWithSignIn(
                    handle: handle,
                    confirmDid: trimmedDid,
                    listener: listener
                )
                await completeLocalResetAfterPurge(summary: summary)
            } catch is CancellationError {
                // Ignored cleanly.
            } catch {
                errorMessage = DernBridge.message(of: error)
            }
        }
    }

    /// Cancels any active PDS purge inspection/reset and dismisses OAuth UI.
    public func clearPdsPurgeState() {
        pdsPurgeTask?.cancel()
        pdsPurgeTask = nil
        oauthController.dismissActiveSession()
        pdsPurgePreview = nil
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = nil
        pdsPurgeLoading = false
        busy = false
    }

    private func cancelPdsPurgeSignIn() {
        pdsPurgeTask?.cancel()
        pdsPurgeTask = nil
        pdsPurgePreview = nil
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = nil
        pdsPurgeLoading = false
        busy = false
    }

    private func completeLocalResetAfterPurge(summary: PdsPurgeSummary) async {
        #if canImport(UIKit)
        AppClipboard.manager.clearIfSensitive()
        #endif
        let nextStatus = await client.status()
        if nextStatus == .notSetUp {
            enclave.deleteStoredKey()
        }
        if let updated = try? sessionStore.update({ state in
            state.lastActiveAccountDid = nil
            state.lastCredentialSyncUnix = nil
            state.syncedPasswordCount = 0
            state.syncedPasskeyCount = 0
            state.syncedTotpCount = 0
        }) {
            sessionPolicy = updated
        }
        sessionStore.clearBackgrounded()
        _ = await CredentialIdentitySync.syncStore(logins: [], passkeys: [], totpEntries: [])
        unlockMethod = try? client.unlockMethod()
        wipeInMemoryState()
        let banner = DernBridge.pdsPurgeCompletionBanner(summary: summary)
        pdsResetBanner = banner
        noticeMessage = banner
        screen = (nextStatus == .notSetUp) ? .welcome : .locked
    }

    // MARK: - Helpers

    private func performBusyAction(_ work: () async throws -> Void) async {
        recordUserActivity()
        busy = true
        defer { busy = false }
        do {
            try await work()
        } catch is CancellationError {
            // Ignored cleanly.
        } catch {
            handleError(error)
        }
    }

    private func handleError(_ error: Error) {
        if DernBridge.isSessionExpired(error) {
            sessionExpired = true
        }
        errorMessage = DernBridge.message(of: error)
    }
}
#endif

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
