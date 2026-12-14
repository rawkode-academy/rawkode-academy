import Contacts
import ContactsUI
import CryptoKit
import Flutter
import Foundation
import LocalAuthentication
import Security
import UIKit
import UniformTypeIdentifiers

/// Native iOS `FlutterMethodChannel` handler for `academy.rawkode.dern/bridge`.
///
/// Implements:
/// - Apple Secure Enclave (P-256 ECIES) device key sealing with
///   `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and `kSecAttrSynchronizable = false`.
/// - `UIPasteboard.general` sensitive copy (`localOnly = true` + 60s expiration)
///   and immediate clearing on lock.
/// - Direct dispatch into UniFFI `DernClient` when `dern_mobileFFI` / generated
///   Swift bindings are built via `scripts/flutter.sh --with-rust-ios`.
public final class DernBridgePlugin: NSObject, FlutterPlugin {
    public static let channelName = "academy.rawkode.dern/bridge"
    private static let appearancePresetKey = "dern.appearance.themePreset"
    private static let appearanceFlavorKey = "dern.appearance.darkFlavor"
    private static let appearanceModeKey = "dern.appearance.themeMode"
    // Older builds wrote the legacy key as true with every appearance change,
    // so only the opt-in key reflects a real choice to fetch website icons.
    private static let appearanceShowWebsiteIconsOptInKey = "dern.appearance.showWebsiteIconsOptIn"
    private static let legacyAppearanceShowWebsiteIconsKey = "dern.appearance.showWebsiteIcons"
    private static let generatorPrefsKey = "dern.generator.defaultPrefsJson"
    private static let contactCardPrefsKey = "dern.contactCard.linkJson"

    private let pasteboard = SensitivePasteboard()
    private let secureEnclave = SecureEnclaveKeyStore()
    private weak var channel: FlutterMethodChannel?
    private let pickerCoordinator = NativePickerCoordinator()
    #if canImport(dern_mobileFFI)
    private let sponsorLock = NSLock()
    private var activeSponsor: PendingSponsorSession?
    #endif

    #if canImport(dern_mobileFFI)
    private lazy var rustClient: DernClient? = {
        guard let container = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: "group.academy.rawkode.dern"
        ) ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first else {
            return nil
        }
        let dir = container.appendingPathComponent("dern", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return DernClient(home: dir.path)
    }()
    #endif

    public static func register(with registrar: FlutterPluginRegistrar) {
        let channel = FlutterMethodChannel(
            name: channelName,
            binaryMessenger: registrar.messenger()
        )
        let instance = DernBridgePlugin()
        instance.channel = channel
        registrar.addMethodCallDelegate(instance, channel: channel)
    }

    public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        let args = call.arguments as? [String: Any] ?? [:]

        switch call.method {
        case "copyToClipboard":
            let text = args["text"] as? String ?? ""
            let sensitive = args["sensitive"] as? Bool ?? false
            let ttl = (args["ttlSeconds"] as? NSNumber)?.doubleValue ?? 60.0
            pasteboard.copy(text, sensitive: sensitive, ttlSeconds: max(5.0, ttl))
            result(nil)

        case "clearClipboard":
            pasteboard.clearIfSensitive()
            result(nil)

        case "getDynamicColorPalette":
            result(nil)

        case "loadAppearancePrefs":
            let defaults = UserDefaults.standard
            let preset = defaults.string(forKey: Self.appearancePresetKey)
            let flavor = defaults.string(forKey: Self.appearanceFlavorKey)
            let mode = defaults.string(forKey: Self.appearanceModeKey)
            let showIcons = defaults.object(forKey: Self.appearanceShowWebsiteIconsOptInKey) as? Bool
            if preset == nil && flavor == nil && mode == nil && showIcons == nil {
                result(nil)
            } else {
                var payload: [String: Any] = [:]
                if let preset { payload["themePreset"] = preset }
                if let flavor { payload["darkFlavor"] = flavor }
                if let mode { payload["themeMode"] = mode }
                if let showIcons { payload["showWebsiteIconsOptIn"] = showIcons ? "true" : "false" }
                result(payload)
            }

        case "saveAppearancePrefs":
            let defaults = UserDefaults.standard
            if let preset = args["themePreset"] as? String {
                defaults.set(preset, forKey: Self.appearancePresetKey)
            } else {
                defaults.removeObject(forKey: Self.appearancePresetKey)
            }
            if let flavor = args["darkFlavor"] as? String {
                defaults.set(flavor, forKey: Self.appearanceFlavorKey)
            } else {
                defaults.removeObject(forKey: Self.appearanceFlavorKey)
            }
            if let mode = args["themeMode"] as? String {
                defaults.set(mode, forKey: Self.appearanceModeKey)
            } else {
                defaults.removeObject(forKey: Self.appearanceModeKey)
            }
            defaults.removeObject(forKey: Self.legacyAppearanceShowWebsiteIconsKey)
            if let showIcons = args["showWebsiteIconsOptIn"] as? Bool {
                defaults.set(showIcons, forKey: Self.appearanceShowWebsiteIconsOptInKey)
            }
            result(nil)

        case "loadGeneratorPrefs":
            result(UserDefaults.standard.string(forKey: Self.generatorPrefsKey))

        case "saveGeneratorPrefs":
            if let json = args["json"] as? String, !json.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                UserDefaults.standard.set(json, forKey: Self.generatorPrefsKey)
            } else {
                UserDefaults.standard.removeObject(forKey: Self.generatorPrefsKey)
            }
            result(nil)

        case "loadContactCardPrefs":
            result(UserDefaults.standard.string(forKey: Self.contactCardPrefsKey))

        case "saveContactCardPrefs":
            if let json = args["json"] as? String, !json.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                UserDefaults.standard.set(json, forKey: Self.contactCardPrefsKey)
            } else {
                UserDefaults.standard.removeObject(forKey: Self.contactCardPrefsKey)
            }
            result(nil)

        case "pickImportFile":
            pickerCoordinator.pickImportFile(result: result)

        case "pickSystemContact":
            pickerCoordinator.pickSystemContact(result: result)

        case "openSignInUrl":
            let url = (args["url"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard let parsed = URL(string: url), parsed.scheme?.lowercased() == "https" else {
                result(
                    FlutterError(
                        code: "DERN_ERROR",
                        message: "Sign-in URL must use https://.",
                        details: nil
                    )
                )
                return
            }
            openSignInUrl(url)
            result(nil)

        default:
            #if canImport(dern_mobileFFI)
            Task { @MainActor in
                await dispatchToRust(method: call.method, args: args, result: result)
            }
            #else
            result(
                FlutterError(
                    code: "UNIMPLEMENTED",
                    message: "Rust dern_mobile XCFramework not bundled. Run `scripts/flutter.sh --with-rust-ios` or use Preview Sandbox.",
                    details: nil
                )
            )
            #endif
        }
    }

    private func openSignInUrl(_ url: String) {
        guard let parsed = URL(string: url), parsed.scheme?.lowercased() == "https" else {
            return
        }
        DispatchQueue.main.async { [weak self] in
            self?.channel?.invokeMethod("onSignInPending", arguments: ["url": url])
            UIApplication.shared.open(parsed)
        }
    }

    private func notifySignInFinished() {
        DispatchQueue.main.async { [weak self] in
            self?.channel?.invokeMethod("onSignInFinished", arguments: nil)
        }
    }

    #if canImport(dern_mobileFFI)
    private func dispatchToRust(
        method: String,
        args: [String: Any],
        result: @escaping FlutterResult
    ) async {
        guard let client = rustClient else {
            result(FlutterError(code: "DERN_ERROR", message: "App group storage unavailable.", details: nil))
            return
        }
        do {
            switch method {
            case "status":
                let st = await client.status()
                switch st {
                case .unlocked: result("unlocked")
                case .locked: result("locked")
                case .notSetUp: result("notSetUp")
                }

            case "unlockMethod":
                let um = await client.unlockMethod()
                switch um {
                case .passphrase: result("passphrase")
                case .deviceKey: result("deviceKey")
                case .none: result(nil)
                }

            case "createWithPasskeys", "recoverWithPasskey":
                defer { notifySignInFinished() }
                guard #available(iOS 18.0, *) else {
                    result(FlutterError(code: "PRF_REQUIRED", message: "iOS 18 and PRF support required.", details: nil))
                    return
                }
                let protection = try await buildProtection(args["protection"] as? [String: Any] ?? [:])
                let mode: PasskeySetup = method == "createWithPasskeys" ?
                    .create(count: UInt8(clamping: args["count"] as? Int ?? 0)) : .recover
                let setup = try await client.setupWithPasskeys(
                    handle: args["handle"] as? String ?? "",
                    settings: AccountRecovery.settings(args["deviceName"] as? String ?? ""),
                    mode: mode, protection: protection,
                    listener: BridgeSetupListener(
                        channel: channel,
                        pasteboard: pasteboard,
                        allowPairingPrompts: false
                    ),
                    provider: AccountRecovery())
                let acc = setup.account
                result(["did": acc.did, "deviceId": acc.deviceId, "deviceName": acc.deviceName,
                        "unavailable": setup.unavailable])

            case "pair":
                defer { notifySignInFinished() }
                let handle = args["handle"] as? String ?? ""
                let deviceName = args["deviceName"] as? String ?? ""
                let ticket = args["ticket"] as? String
                let prot = try await buildProtection(args["protection"] as? [String: Any] ?? [:])
                let listener = BridgeSetupListener(
                    channel: channel,
                    pasteboard: pasteboard,
                    allowPairingPrompts: true
                )
                let acc = try await client.pair(
                    handle: handle,
                    deviceName: deviceName,
                    protection: prot,
                    ticket: ticket,
                    listener: listener
                )
                result(["did": acc.did, "deviceId": acc.deviceId, "deviceName": acc.deviceName])

            case "recoveryPasskeys":
                let state = try await client.recoveryPasskeys()
                result(["revision": state.revision, "handles": state.handles])
            case "manageRecoveryPasskey":
                let action: RecoveryAction
                switch args["action"] as? String {
                case "test": action = .test
                case "add": action = .add
                case "remove": action = .remove
                case "replace": action = .replace
                default:
                    result(FlutterError(code: "INVALID_ACTION", message: "Unknown recovery action.", details: nil))
                    return
                }
                let outcome = try await client.manageRecoveryPasskey(
                    action: action, revision: args["revision"] as? String ?? "",
                    target: args["target"] as? String, settings: AccountRecovery.settings("Device"),
                    provider: AccountRecovery())
                var payload: [String: Any] = ["failedVaults": outcome.failedVaults]
                if let handle = outcome.handle { payload["handle"] = handle }
                result(payload)
            case "replacePasskeys":
                let failedVaults = try await client.replacePasskeys(count: UInt8(clamping: args["count"] as? Int ?? 0),
                    settings: AccountRecovery.settings("Device"), provider: AccountRecovery())
                result(["failedVaults": failedVaults])
            case "revokeDeviceWithPasskey":
                let revoked = try await client.revokeDeviceWithPasskey(
                    deviceId: args["deviceId"] as? String ?? "", settings: AccountRecovery.settings("Device"),
                    provider: AccountRecovery())
                result(["rotatedVaults": revoked.rotatedVaults, "failedVaults": revoked.failedVaults,
                        "cascadeRevokedIds": revoked.cascadeRevokedIds])

            case "lock":
                cancelActiveSponsor()
                pasteboard.clearIfSensitive()
                await client.lock()
                result(nil)

            case "unlock":
                let prot = try await buildProtection(args["protection"] as? [String: Any] ?? [:])
                let acc = try await client.unlock(protection: prot)
                result(["did": acc.did, "deviceId": acc.deviceId, "deviceName": acc.deviceName])

            case "reauthorize":
                defer { notifySignInFinished() }
                try await client.reauthorize(listener: BridgeSignInListener(channel: channel))
                result(nil)

            case "submitOAuthCallback":
                let url = args["url"] as? String ?? ""
                try client.submitOauthCallback(callbackUrl: url)
                result(nil)

            case "cancelPendingOAuth":
                client.cancelPendingOauth()
                notifySignInFinished()
                result(nil)

            case "previewPurgePds":
                let s = try await client.previewPurgePds()
                result(pdsPurgeMap(s))

            case "purgePdsAndReset":
                let confirmDid = args["confirmDid"] as? String ?? ""
                let wipeLocal = args["wipeLocal"] as? Bool ?? true
                let prot = try await buildProtectionFromReauth(args["auth"] as? [String: Any] ?? [:])
                let s = try await client.purgePdsAndReset(
                    confirmDid: confirmDid,
                    protection: prot,
                    wipeLocal: wipeLocal
                )
                if wipeLocal {
                    secureEnclave.deleteStoredKey()
                }
                result(pdsPurgeMap(s))

            case "previewPurgePdsWithSignIn":
                defer { notifySignInFinished() }
                let handle = args["handle"] as? String ?? ""
                let s = try await client.previewPurgePdsWithSignIn(
                    handle: handle,
                    listener: BridgeSignInListener(channel: channel)
                )
                result(pdsPurgeMap(s))

            case "purgePdsWithSignIn":
                defer { notifySignInFinished() }
                let handle = args["handle"] as? String ?? ""
                let confirmDid = args["confirmDid"] as? String ?? ""
                let s = try await client.purgePdsWithSignIn(
                    handle: handle,
                    confirmDid: confirmDid,
                    listener: BridgeSignInListener(channel: channel)
                )
                result(pdsPurgeMap(s))

            case "exportPasskeysCxfAuthorized":
                let vault = args["vault"] as? String
                let auth = args["auth"] as? [String: Any] ?? [:]
                let acknowledged = auth["acknowledgedRisk"] as? Bool ?? false
                let prot = try await buildProtectionFromReauth(auth)
                let cxf = try await client.exportPasskeysCxf(
                    vault: vault,
                    protection: prot,
                    acknowledgedRisk: acknowledged
                )
                result(cxf)

            case "exportPlaintextAuthorized":
                let format = args["format"] as? String ?? "csv"
                let auth = args["auth"] as? [String: Any] ?? [:]
                let acknowledged = auth["acknowledgedRisk"] as? Bool ?? false
                // Spreadsheet-safe CSV unless the caller explicitly asks for exact values.
                let exactCsv = args["exactCsv"] as? Bool ?? false
                let prot = try await buildProtectionFromReauth(auth)
                let res = try await client.exportPlaintextReauth(
                    format: format,
                    protection: prot,
                    acknowledgedRisk: acknowledged,
                    exactCsv: exactCsv
                )
                result([
                    "format": res.format,
                    "contents": res.contents,
                    "securityWarning": res.securityWarning,
                ])

            case "itemTypes":
                let vault = args["vault"] as? String ?? ""
                let types = try await client.itemTypes(vault: vault)
                result(types.map { info in
                    [
                        "kind": info.kind,
                        "description": info.description,
                        "open": info.`open`,
                        "fields": info.fields.map { f in
                            let tierStr: String
                            switch f.tier {
                            case .primary: tierStr = "primary"
                            case .secondary: tierStr = "secondary"
                            case .tertiary: tierStr = "tertiary"
                            }
                            var fieldMap: [String: Any] = [
                                "key": f.key,
                                "required": f.required,
                                "secret": f.secret,
                                "multiline": f.multiline,
                                "tier": tierStr,
                            ]
                            if let hint = f.hint {
                                fieldMap["hint"] = hint
                            }
                            return fieldMap
                        },
                    ] as [String: Any]
                })

            case "startAddDevice":
                let rawTicket = (args["ticket"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
                let ticketArg = (rawTicket?.isEmpty == false) ? rawTicket : nil
                cancelActiveSponsor()
                let session = PendingSponsorSession(initialTicket: ticketArg ?? "")
                setActiveSponsor(session)
                let listener = BridgeSponsorListener(session: session)
                if let t = ticketArg {
                    session.completeTicket(t)
                }
                session.task = Task.detached {
                    do {
                        let added = try await client.addDevice(ticket: ticketArg, listener: listener)
                        session.completeResult(added)
                    } catch {
                        session.fail(error)
                    }
                }
                do {
                    _ = try await session.awaitTicket()
                    result(session.toMap())
                } catch {
                    clearActiveSponsor(ifMatches: session)
                    throw error
                }

            case "pollAddDevice":
                result(getActiveSponsor()?.toMap())

            case "approveAddDevice":
                guard let session = getActiveSponsor() else {
                    result(FlutterError(code: "DERN_ERROR", message: "No active device pairing session.", details: nil))
                    return
                }
                let approve = args["approve"] as? Bool ?? false
                session.resolveApproval(approve)
                if !approve {
                    clearActiveSponsor(ifMatches: session)
                    result(FlutterError(code: "DERN_ERROR", message: "Device pairing rejected.", details: nil))
                    return
                }
                defer { clearActiveSponsor(ifMatches: session) }
                let added = try await session.awaitResult()
                var summaryMap: [String: Any] = [
                    "id": added.id,
                    "name": added.name,
                    "kind": added.kind,
                    "thisDevice": added.thisDevice,
                    "revoked": added.revoked,
                ]
                if let issuerId = added.issuerId { summaryMap["issuerId"] = issuerId }
                if let issuerName = added.issuerName { summaryMap["issuerName"] = issuerName }
                result(summaryMap)

            case "cancelAddDevice":
                cancelActiveSponsor()
                result(nil)

            default:
                result(FlutterError(code: "UNIMPLEMENTED", message: "Unsupported native method: \(method)", details: nil))
            }
        } catch let err as DernError {
            switch err {
            case .SessionExpired(let reason):
                result(FlutterError(code: "SESSION_EXPIRED", message: reason, details: nil))
            case .Failed(let reason):
                result(FlutterError(code: "DERN_ERROR", message: reason, details: nil))
            }
        } catch {
            result(FlutterError(code: "DERN_ERROR", message: error.localizedDescription, details: nil))
        }
    }

    private func buildProtectionFromReauth(_ auth: [String: Any]) async throws -> Protection {
        if let pass = auth["reauthPassphrase"] as? String, !pass.isEmpty, !secureEnclave.hasStoredKey {
            return .passphrase(passphrase: pass)
        }
        if secureEnclave.hasStoredKey {
            return try await buildProtection(["kind": "deviceKey"])
        }
        return .passphrase(passphrase: auth["reauthPassphrase"] as? String ?? "")
    }

    private func buildProtection(_ dict: [String: Any]) async throws -> Protection {
        let kind = dict["kind"] as? String ?? "passphrase"
        if kind == "deviceKey" {
            let keyData: Data
            if secureEnclave.hasStoredKey {
                keyData = try await secureEnclave.unwrapDeviceKey(reason: "Unlock Dern")
            } else {
                let requireCurrent = dict["invalidateOnNewBiometric"] as? Bool ?? false
                keyData = try await secureEnclave.createAndStoreDeviceKey(requireCurrentBiometry: requireCurrent)
            }
            return .deviceKey(key: keyData)
        }
        return .passphrase(passphrase: dict["passphrase"] as? String ?? "")
    }

    private func pdsPurgeMap(_ summary: PdsPurgeSummary) -> [String: Any] {
        [
            "did": summary.did,
            "publicRecordCount": Int(summary.publicRecordCount),
            "ownedVaultSpaces": summary.ownedVaultSpaces,
            "pairingSpaces": summary.pairingSpaces,
            "sharedVaultSpaces": summary.sharedVaultSpaces,
            "spaceRecordCount": Int(summary.spaceRecordCount),
        ]
    }

    private final class BridgeSignInListener: SignInListener, @unchecked Sendable {
        private weak var channel: FlutterMethodChannel?

        init(channel: FlutterMethodChannel?) {
            self.channel = channel
        }

        func openSignIn(url: String) {
            guard let parsed = URL(string: url), parsed.scheme?.lowercased() == "https" else {
                return
            }
            DispatchQueue.main.async { [weak self] in
                self?.channel?.invokeMethod("onSignInPending", arguments: ["url": url])
                UIApplication.shared.open(parsed)
            }
        }
    }

    private final class BridgeSetupListener: SetupListener, @unchecked Sendable {
        private weak var channel: FlutterMethodChannel?
        private let pasteboard: SensitivePasteboard
        private let allowPairingPrompts: Bool

        init(
            channel: FlutterMethodChannel?,
            pasteboard: SensitivePasteboard,
            allowPairingPrompts: Bool
        ) {
            self.channel = channel
            self.pasteboard = pasteboard
            self.allowPairingPrompts = allowPairingPrompts
        }

        func openSignIn(url: String) {
            guard let parsed = URL(string: url), parsed.scheme?.lowercased() == "https" else {
                return
            }
            DispatchQueue.main.async { [weak self] in
                self?.channel?.invokeMethod("onSignInPending", arguments: ["url": url])
                UIApplication.shared.open(parsed)
            }
        }

        func showTicket(ticket: String) {
            DispatchQueue.main.async { [weak self] in
                self?.channel?.invokeMethod("onSignInFinished", arguments: nil)
            }
            guard allowPairingPrompts else { return }
            Task { @MainActor in
                guard let presenter = Self.topViewController() else { return }
                let alert = UIAlertController(
                    title: "Pairing ticket",
                    message: "Paste or scan this ticket on your already enrolled device:\n\n\(ticket)",
                    preferredStyle: .alert
                )
                let pasteboard = self.pasteboard
                alert.addAction(UIAlertAction(title: "Copy ticket", style: .default) { _ in
                    // The ticket holds the pairing secret: keep it on this
                    // device, let it expire, and wipe it on lock.
                    pasteboard.copy(ticket, sensitive: true, ttlSeconds: 60)
                })
                alert.addAction(UIAlertAction(title: "Hide", style: .cancel))
                presenter.present(alert, animated: true)
            }
        }

        func approvePairingCode(code: String) -> Bool {
            DispatchQueue.main.async { [weak self] in
                self?.channel?.invokeMethod("onSignInFinished", arguments: nil)
            }
            guard allowPairingPrompts else { return false }
            let semaphore = DispatchSemaphore(value: 0)
            var approved = false
            Task { @MainActor in
                guard let presenter = Self.topViewController() else {
                    semaphore.signal()
                    return
                }
                let alert = UIAlertController(
                    title: "Approve device pairing",
                    message: "Check that this pairing code matches your other device:\n\n\(code)",
                    preferredStyle: .alert
                )
                alert.addAction(UIAlertAction(title: "Codes match", style: .default) { _ in
                    approved = true
                    semaphore.signal()
                })
                alert.addAction(UIAlertAction(title: "Reject", style: .cancel) { _ in
                    approved = false
                    semaphore.signal()
                })
                presenter.present(alert, animated: true)
            }
            semaphore.wait()
            return approved
        }

        @MainActor
        private static func topViewController() -> UIViewController? {
            let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            let root = scenes.flatMap(\.windows).first(where: \.isKeyWindow)?.rootViewController
            var current = root
            while let presented = current?.presentedViewController {
                current = presented
            }
            return current
        }
    }

    private func getActiveSponsor() -> PendingSponsorSession? {
        sponsorLock.lock()
        defer { sponsorLock.unlock() }
        return activeSponsor
    }

    private func setActiveSponsor(_ session: PendingSponsorSession) {
        sponsorLock.lock()
        activeSponsor = session
        sponsorLock.unlock()
    }

    private func clearActiveSponsor(ifMatches session: PendingSponsorSession) {
        sponsorLock.lock()
        if activeSponsor === session {
            activeSponsor = nil
        }
        sponsorLock.unlock()
    }

    private func cancelActiveSponsor() {
        sponsorLock.lock()
        let prev = activeSponsor
        activeSponsor = nil
        sponsorLock.unlock()
        prev?.cancel()
    }

    private final class PendingSponsorSession: @unchecked Sendable {
        private let lock = NSLock()
        private let approvalSemaphore = DispatchSemaphore(value: 0)
        private var ticketValue: String
        private var sasCodeValue = ""
        private var peerNameValue: String?
        private var peerKindValue: String?
        private var stateValue = "waitingForPeer"
        private var errorValue: String?
        private var approvedValue = false
        private var ticketContinuation: CheckedContinuation<String, Error>?
        private var ticketOutcome: Result<String, Error>?
        private var resultContinuation: CheckedContinuation<DeviceSummary, Error>?
        private var resultOutcome: Result<DeviceSummary, Error>?
        var task: Task<Void, Never>?

        init(initialTicket: String) {
            self.ticketValue = initialTicket
        }

        func completeTicket(_ ticket: String) {
            lock.lock()
            ticketValue = ticket
            ticketOutcome = .success(ticket)
            let cont = ticketContinuation
            ticketContinuation = nil
            lock.unlock()
            cont?.resume(returning: ticket)
        }

        func awaitTicket() async throws -> String {
            try await withCheckedThrowingContinuation { cont in
                lock.lock()
                if let outcome = ticketOutcome {
                    lock.unlock()
                    cont.resume(with: outcome)
                } else {
                    ticketContinuation = cont
                    lock.unlock()
                }
            }
        }

        func setApprovalPrompt(name: String, kind: String, code: String) -> Bool {
            lock.lock()
            peerNameValue = name
            peerKindValue = kind
            sasCodeValue = code
            stateValue = "awaitingApproval"
            lock.unlock()
            approvalSemaphore.wait()
            lock.lock()
            let decision = approvedValue
            lock.unlock()
            return decision
        }

        func resolveApproval(_ approve: Bool) {
            lock.lock()
            approvedValue = approve
            if !approve {
                stateValue = "rejected"
            }
            lock.unlock()
            approvalSemaphore.signal()
            if !approve {
                task?.cancel()
            }
        }

        func completeResult(_ device: DeviceSummary) {
            lock.lock()
            stateValue = "done"
            resultOutcome = .success(device)
            let cont = resultContinuation
            resultContinuation = nil
            lock.unlock()
            cont?.resume(returning: device)
        }

        func awaitResult() async throws -> DeviceSummary {
            try await withCheckedThrowingContinuation { cont in
                lock.lock()
                if let outcome = resultOutcome {
                    lock.unlock()
                    cont.resume(with: outcome)
                } else {
                    resultContinuation = cont
                    lock.unlock()
                }
            }
        }

        func fail(_ error: Error) {
            lock.lock()
            stateValue = "failed"
            errorValue = error.localizedDescription
            if ticketOutcome == nil {
                ticketOutcome = .failure(error)
            }
            if resultOutcome == nil {
                resultOutcome = .failure(error)
            }
            let tCont = ticketContinuation
            ticketContinuation = nil
            let rCont = resultContinuation
            resultContinuation = nil
            lock.unlock()
            tCont?.resume(throwing: error)
            rCont?.resume(throwing: error)
        }

        func cancel() {
            lock.lock()
            approvedValue = false
            stateValue = "cancelled"
            lock.unlock()
            approvalSemaphore.signal()
            task?.cancel()
        }

        func toMap() -> [String: Any] {
            lock.lock()
            defer { lock.unlock() }
            var map: [String: Any] = [
                "ticket": ticketValue,
                "sasCode": sasCodeValue,
                "completed": stateValue == "done",
                "state": stateValue,
            ]
            if let peerNameValue { map["peerName"] = peerNameValue }
            if let peerKindValue { map["peerKind"] = peerKindValue }
            if let errorValue { map["error"] = errorValue }
            return map
        }
    }

    private final class BridgeSponsorListener: SponsorListener, @unchecked Sendable {
        private let session: PendingSponsorSession

        init(session: PendingSponsorSession) {
            self.session = session
        }

        func showTicket(ticket: String) {
            session.completeTicket(ticket)
        }

        func approve(name: String, kind: String, code: String) -> Bool {
            session.setApprovalPrompt(name: name, kind: kind, code: code)
        }
    }
    #endif
}

private final class SensitivePasteboard {
    private var expectedDigest: Data?
    private var clearWorkItem: DispatchWorkItem?

    func copy(_ value: String, sensitive: Bool, ttlSeconds: TimeInterval) {
        var options: [UIPasteboard.OptionsKey: Any] = [:]
        if sensitive {
            options[.localOnly] = true
            options[.expirationDate] = Date().addingTimeInterval(ttlSeconds)
        }
        UIPasteboard.general.setItems([[UTType.plainText.identifier: value]], options: options)

        guard sensitive else { return }
        expectedDigest = Data(SHA256.hash(data: Data(value.utf8)))
        clearWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.clearIfSensitive()
        }
        clearWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + ttlSeconds, execute: item)
    }

    func clearIfSensitive() {
        clearWorkItem?.cancel()
        clearWorkItem = nil
        guard let expected = expectedDigest else { return }
        expectedDigest = nil
        if let current = UIPasteboard.general.string {
            let digest = Data(SHA256.hash(data: Data(current.utf8)))
            if digest == expected {
                UIPasteboard.general.items = []
            }
        } else {
            UIPasteboard.general.items = []
        }
    }
}

private final class SecureEnclaveKeyStore {
    private static let envelopeService = "academy.rawkode.dern.device-envelope"
    private static let envelopeAccount = "active"
    private static let keyTagPrefix = "academy.rawkode.dern.se.device-key."

    private struct Envelope: Codable {
        let keyTag: String
        let biometryCurrentSetOnly: Bool
        let sealedKey: Data
    }

    var hasStoredKey: Bool {
        loadEnvelope() != nil
    }

    func createAndStoreDeviceKey(requireCurrentBiometry: Bool) async throws -> Data {
        let context = LAContext()
        let policy: LAPolicy = requireCurrentBiometry
            ? .deviceOwnerAuthenticationWithBiometrics
            : .deviceOwnerAuthentication
        try await evaluate(context: context, policy: policy, reason: "Protect Dern keys on this device")

        var rawKey = Data(count: 32)
        let status = rawKey.withUnsafeMutableBytes { buf -> OSStatus in
            guard let base = buf.baseAddress else { return errSecParam }
            return SecRandomCopyBytes(kSecRandomDefault, 32, base)
        }
        guard status == errSecSuccess else {
            throw NSError(domain: "DernSecureEnclave", code: Int(status))
        }

        let tag = Self.keyTagPrefix + UUID().uuidString
        let flags: SecAccessControlCreateFlags = requireCurrentBiometry
            ? [.privateKeyUsage, .biometryCurrentSet]
            : [.privateKeyUsage, .userPresence]
        var aclErr: Unmanaged<CFError>?
        guard let acl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            flags,
            &aclErr
        ) else {
            throw aclErr?.takeRetainedValue() ?? NSError(domain: "DernSecureEnclave", code: -1)
        }

        let tagData = Data(tag.utf8)
        let attrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecPrivateKeyAttrs as String: [
                kSecAttrIsPermanent as String: true,
                kSecAttrApplicationTag as String: tagData,
                kSecAttrAccessControl as String: acl,
                kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            ],
        ]
        var keyErr: Unmanaged<CFError>?
        guard let privateKey = SecKeyCreateRandomKey(attrs as CFDictionary, &keyErr),
              let publicKey = SecKeyCopyPublicKey(privateKey) else {
            throw keyErr?.takeRetainedValue() ?? NSError(domain: "DernSecureEnclave", code: -2)
        }
        var encErr: Unmanaged<CFError>?
        guard let sealed = SecKeyCreateEncryptedData(
            publicKey,
            .eciesEncryptionCofactorVariableIVX963SHA256AESGCM,
            rawKey as CFData,
            &encErr
        ) as Data? else {
            throw encErr?.takeRetainedValue() ?? NSError(domain: "DernSecureEnclave", code: -3)
        }

        let env = Envelope(keyTag: tag, biometryCurrentSetOnly: requireCurrentBiometry, sealedKey: sealed)
        saveEnvelope(try JSONEncoder().encode(env))
        return rawKey
    }

    func unwrapDeviceKey(reason: String) async throws -> Data {
        guard let env = loadEnvelope() else {
            throw NSError(domain: "DernSecureEnclave", code: Int(errSecItemNotFound))
        }
        let context = LAContext()
        let policy: LAPolicy = env.biometryCurrentSetOnly
            ? .deviceOwnerAuthenticationWithBiometrics
            : .deviceOwnerAuthentication
        try await evaluate(context: context, policy: policy, reason: reason)

        let query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrApplicationTag as String: Data(env.keyTag.utf8),
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecUseAuthenticationContext as String: context,
            kSecReturnRef as String: true,
        ]
        var ref: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &ref) == errSecSuccess,
              let cfRef = ref,
              CFGetTypeID(cfRef) == SecKeyGetTypeID() else {
            throw NSError(domain: "DernSecureEnclave", code: Int(errSecAuthFailed))
        }
        let privateKey = unsafeDowncast(cfRef, to: SecKey.self)
        var decErr: Unmanaged<CFError>?
        guard let plain = SecKeyCreateDecryptedData(
            privateKey,
            .eciesEncryptionCofactorVariableIVX963SHA256AESGCM,
            env.sealedKey as CFData,
            &decErr
        ) as Data? else {
            throw decErr?.takeRetainedValue() ?? NSError(domain: "DernSecureEnclave", code: Int(errSecAuthFailed))
        }
        return plain
    }

    func deleteStoredKey() {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.envelopeService,
            kSecAttrAccount as String: Self.envelopeAccount,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        SecItemDelete(query as CFDictionary)
    }

    private func saveEnvelope(_ data: Data) {
        deleteStoredKey()
        let attrs: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.envelopeService,
            kSecAttrAccount as String: Self.envelopeAccount,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecValueData as String: data,
        ]
        SecItemAdd(attrs as CFDictionary, nil)
    }

    private func loadEnvelope() -> Envelope? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.envelopeService,
            kSecAttrAccount as String: Self.envelopeAccount,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnData as String: true,
        ]
        var ref: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &ref) == errSecSuccess,
              let data = ref as? Data else {
            return nil
        }
        return try? JSONDecoder().decode(Envelope.self, from: data)
    }

    private func evaluate(context: LAContext, policy: LAPolicy, reason: String) async throws {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            context.evaluatePolicy(policy, localizedReason: reason) { ok, err in
                if ok {
                    cont.resume()
                } else {
                    cont.resume(throwing: err ?? NSError(domain: "DernLAContext", code: -1))
                }
            }
        }
    }
}

private final class NativePickerCoordinator: NSObject, UIDocumentPickerDelegate, CNContactPickerDelegate {
    private var pendingFileResult: FlutterResult?
    private var pendingContactResult: FlutterResult?

    func pickImportFile(result: @escaping FlutterResult) {
        DispatchQueue.main.async { [weak self] in
            guard let self else {
                result(nil)
                return
            }
            guard self.pendingFileResult == nil else {
                result(FlutterError(code: "DERN_PICKER_BUSY", message: "A file picker dialog is already open.", details: nil))
                return
            }
            guard let presenter = Self.topViewController() else {
                result(nil)
                return
            }
            self.pendingFileResult = result
            let types = [
                UTType(filenameExtension: "1pux"),
                UTType("com.agilebits.1pux"),
                UTType.commaSeparatedText,
                UTType.json,
                UTType.data,
                UTType.item,
            ].compactMap { $0 }
            let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
            picker.delegate = self
            picker.allowsMultipleSelection = false
            presenter.present(picker, animated: true)
        }
    }

    func pickSystemContact(result: @escaping FlutterResult) {
        DispatchQueue.main.async { [weak self] in
            guard let self else {
                result(nil)
                return
            }
            guard self.pendingContactResult == nil else {
                result(FlutterError(code: "DERN_PICKER_BUSY", message: "A contact picker dialog is already open.", details: nil))
                return
            }
            guard let presenter = Self.topViewController() else {
                result(nil)
                return
            }
            self.pendingContactResult = result
            let picker = CNContactPickerViewController()
            picker.delegate = self
            presenter.present(picker, animated: true)
        }
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let finish = pendingFileResult else { return }
        pendingFileResult = nil
        guard let url = urls.first else {
            finish(nil)
            return
        }
        DispatchQueue.global(qos: .userInitiated).async {
            let scoped = url.startAccessingSecurityScopedResource()
            defer {
                if scoped { url.stopAccessingSecurityScopedResource() }
            }
            do {
                let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
                if let size = attrs[.size] as? NSNumber, size.int64Value > 50 * 1024 * 1024 {
                    DispatchQueue.main.async {
                        finish(FlutterError(code: "DERN_FILE_PICK_ERROR", message: "Import file exceeds 50 MB limit.", details: nil))
                    }
                    return
                }
                let data = try Data(contentsOf: url)
                let filename = url.lastPathComponent.isEmpty ? "import.bin" : url.lastPathComponent
                DispatchQueue.main.async {
                    finish([
                        "filename": filename,
                        "bytes": FlutterStandardTypedData(bytes: data),
                    ])
                }
            } catch {
                DispatchQueue.main.async {
                    finish(FlutterError(code: "DERN_FILE_PICK_ERROR", message: error.localizedDescription, details: nil))
                }
            }
        }
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        guard let finish = pendingFileResult else { return }
        pendingFileResult = nil
        finish(nil)
    }

    func contactPicker(_ picker: CNContactPickerViewController, didSelect contact: CNContact) {
        guard let finish = pendingContactResult else { return }
        pendingContactResult = nil
        let emails = contact.emailAddresses
            .map { ($0.value as String).trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let phones = contact.phoneNumbers
            .map { $0.value.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let address = contact.postalAddresses.first?.value
        let fullName = CNContactFormatter.string(from: contact, style: .fullName)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let given = contact.givenName.trimmingCharacters(in: .whitespacesAndNewlines)
        let family = contact.familyName.trimmingCharacters(in: .whitespacesAndNewlines)
        let display = (fullName?.isEmpty == false ? fullName : nil)
            ?? emails.first
            ?? phones.first
            ?? "My Contact Card"
        let company = contact.organizationName.trimmingCharacters(in: .whitespacesAndNewlines)
        let jobTitle = contact.jobTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let website = (contact.urlAddresses.first?.value as String?)?
            .trimmingCharacters(in: .whitespacesAndNewlines)

        let payload: [String: Any?] = [
            "contactUri": "ios://contact/\(contact.identifier)",
            "lookupKey": contact.identifier,
            "displayName": display,
            "givenName": given.isEmpty ? nil : given,
            "familyName": family.isEmpty ? nil : family,
            "emails": emails,
            "phones": phones,
            "company": company.isEmpty ? nil : company,
            "jobTitle": jobTitle.isEmpty ? nil : jobTitle,
            "street": address?.street.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
            "city": address?.city.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
            "state": address?.state.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
            "postalCode": address?.postalCode.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
            "country": address?.country.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
            "website": (website?.isEmpty == false ? website : nil),
            "note": nil,
        ]
        // Filter NSNull-compatible dictionary values cleanly for FlutterMethodChannel.
        let clean = payload.mapValues { $0 ?? NSNull() }
        finish(clean)
    }

    func contactPickerDidCancel(_ picker: CNContactPickerViewController) {
        guard let finish = pendingContactResult else { return }
        pendingContactResult = nil
        finish(nil)
    }

    private static func topViewController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let root = scenes.flatMap(\.windows).first(where: \.isKeyWindow)?.rootViewController
        var current = root
        while let presented = current?.presentedViewController {
            current = presented
        }
        return current
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
