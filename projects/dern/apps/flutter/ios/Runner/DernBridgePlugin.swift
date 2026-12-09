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

    private let pasteboard = SensitivePasteboard()
    private let secureEnclave = SecureEnclaveKeyStore()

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

            case "lock":
                pasteboard.clearIfSensitive()
                await client.lock()
                result(nil)

            case "unlock":
                let prot = try await buildProtection(args["protection"] as? [String: Any] ?? [:])
                let acc = try await client.unlock(protection: prot)
                result(["did": acc.did, "deviceId": acc.deviceId, "deviceName": acc.deviceName])

            case "previewPurgePds":
                let s = try await client.previewPurgePds()
                result(pdsPurgeMap(s))

            case "purgePdsAndReset":
                let confirmDid = args["confirmDid"] as? String ?? ""
                let wipeLocal = args["wipeLocal"] as? Bool ?? true
                let s = try await client.purgePdsAndReset(confirmDid: confirmDid, wipeLocal: wipeLocal)
                if wipeLocal {
                    secureEnclave.deleteStoredKey()
                }
                result(pdsPurgeMap(s))

            case "previewPurgePdsWithSignIn":
                let handle = args["handle"] as? String ?? ""
                let s = try await client.previewPurgePdsWithSignIn(
                    handle: handle,
                    listener: BridgeSignInListener()
                )
                result(pdsPurgeMap(s))

            case "purgePdsWithSignIn":
                let handle = args["handle"] as? String ?? ""
                let confirmDid = args["confirmDid"] as? String ?? ""
                let s = try await client.purgePdsWithSignIn(
                    handle: handle,
                    confirmDid: confirmDid,
                    listener: BridgeSignInListener()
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
                let prot = try await buildProtectionFromReauth(auth)
                let res = try await client.exportPlaintextReauth(
                    format: format,
                    protection: prot,
                    acknowledgedRisk: acknowledged
                )
                result([
                    "format": res.format,
                    "contents": res.contents,
                    "securityWarning": res.securityWarning,
                ])

            default:
                result(FlutterError(code: "UNIMPLEMENTED", message: "Unsupported native method: \(method)", details: nil))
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

    private final class BridgeSignInListener: SignInListener {
        func openSignIn(url: String) {
            guard let parsed = URL(string: url), parsed.scheme?.lowercased() == "https" else {
                return
            }
            DispatchQueue.main.async {
                UIApplication.shared.open(parsed)
            }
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
