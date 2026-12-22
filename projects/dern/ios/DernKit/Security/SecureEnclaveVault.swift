import CryptoKit
import Foundation
import LocalAuthentication
import Security

/// Staged 32-byte device key sealed under Secure Enclave / hardware Keychain
/// until keyring save succeeds, preventing orphaned keys on crash or failure.
public final class StagedDeviceKey: @unchecked Sendable {
    public private(set) var keyData: Data
    public let biometryCurrentSetOnly: Bool
    private let onCommit: @Sendable () throws -> Void
    private let onRollback: @Sendable () -> Void
    private let lock = NSLock()
    private var finalized = false

    public init(
        keyData: Data,
        biometryCurrentSetOnly: Bool = false,
        onCommit: @escaping @Sendable () throws -> Void,
        onRollback: @escaping @Sendable () -> Void
    ) {
        self.keyData = keyData
        self.biometryCurrentSetOnly = biometryCurrentSetOnly
        self.onCommit = onCommit
        self.onRollback = onRollback
    }

    /// Promotes the staged Keychain/Secure Enclave wrapping key and retires any previous key.
    public func commit() throws {
        lock.lock()
        defer { lock.unlock() }
        guard !finalized else { return }
        finalized = true
        try onCommit()
        wipeKeyBytesLocked()
    }

    /// Discards the staged wrapping key and wipes raw key bytes from memory.
    public func rollback() {
        lock.lock()
        defer { lock.unlock() }
        guard !finalized else { return }
        finalized = true
        wipeKeyBytesLocked()
        onRollback()
    }

    deinit {
        lock.lock()
        defer { lock.unlock() }
        wipeKeyBytesLocked()
    }

    private func wipeKeyBytesLocked() {
        guard !keyData.isEmpty else { return }
        keyData.resetBytes(in: 0..<keyData.count)
        keyData = Data()
    }
}

/// Errors raised during Secure Enclave / Keychain device key operations.
public enum SecureEnclaveError: LocalizedError, Sendable {
    case biometryUnavailable(String)
    case accessControlCreationFailed(OSStatus)
    case keyGenerationFailed(OSStatus)
    case keyNotFound
    case biometryInvalidated
    case encryptionFailed(String)
    case decryptionFailed(String)
    case invalidEnvelope
    case userVerificationFailed(String)

    public var errorDescription: String? {
        switch self {
        case .biometryUnavailable(let detail):
            return "Device authentication is unavailable: \(detail)"
        case .accessControlCreationFailed(let status):
            return "Could not configure Keychain access control (OSStatus \(status))."
        case .keyGenerationFailed(let status):
            return "Could not create Secure Enclave key (OSStatus \(status))."
        case .keyNotFound:
            return "No hardware-protected key is stored on this device."
        case .biometryInvalidated:
            return "Face ID or Touch ID changed, so the device key was invalidated. Re-pair this iPhone or recover with an enrolled passkey."
        case .encryptionFailed(let detail):
            return "Could not seal device key: \(detail)"
        case .decryptionFailed(let detail):
            return "Could not unwrap device key: \(detail)"
        case .invalidEnvelope:
            return "Stored hardware key envelope is corrupted."
        case .userVerificationFailed(let detail):
            return "Biometric verification did not complete: \(detail)"
        }
    }
}

/// Persisted envelope holding the ECIES-wrapped 32-byte keyring key.
/// Contains zero plaintext key material.
public struct WrappedDeviceKeyEnvelope: Codable, Equatable, Sendable {
    public var version: UInt8
    public var keyTag: String
    public var biometryCurrentSetOnly: Bool
    public var usesSecureEnclave: Bool
    public var sealedKey: Data

    public init(
        version: UInt8 = 2,
        keyTag: String,
        biometryCurrentSetOnly: Bool,
        usesSecureEnclave: Bool,
        sealedKey: Data
    ) {
        self.version = version
        self.keyTag = keyTag
        self.biometryCurrentSetOnly = biometryCurrentSetOnly
        self.usesSecureEnclave = usesSecureEnclave
        self.sealedKey = sealedKey
    }
}

/// Protocol abstracting hardware-backed device key wrapping and WebAuthn UV checks.
public protocol DeviceKeySealing: Sendable {
    var deviceAuthAvailable: Bool { get }
    var strongBiometryAvailable: Bool { get }
    var hasStoredKey: Bool { get }
    func createDeviceKey(requireCurrentBiometry: Bool, reason: String) async throws -> StagedDeviceKey
    func unwrapDeviceKey(reason: String) async throws -> Data
    func verifyUserForPasskeyCeremony(reason: String, challenge: Data) async throws -> Bool
    func deleteStoredKey()
}

/// Seals Dern's 32-byte keyring protection key inside the Apple Secure Enclave
/// (P-256 ECIES) with explicit `SecAccessControlCreateWithFlags`
/// (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, `.privateKeyUsage`,
/// `.biometryCurrentSet` or `.userPresence`) and `kSecAttrSynchronizable = false`
/// so unlock keys never leave this device or sync via iCloud Keychain.
public final class SecureEnclaveVault: DeviceKeySealing, @unchecked Sendable {
    private static let keyTagPrefix = "academy.rawkode.dern.se.device-key."
    private static let uvKeyTag = "academy.rawkode.dern.se.passkey-uv.v1"
    private static let envelopeKeychainService = "academy.rawkode.dern.device-envelope"
    private static let envelopeKeychainAccount = "active"
    private static let envelopeFileName = "device-key-envelope.json"

    private let containerDir: URL
    private let accessGroup: String?
    private let fileManager: FileManager

    public init(
        containerDir: URL,
        accessGroup: String? = AppGroupConfig.keychainAccessGroup,
        fileManager: FileManager = .default
    ) {
        self.containerDir = containerDir
        self.accessGroup = accessGroup
        self.fileManager = fileManager
    }

    public convenience init() throws {
        let root = try AppGroupConfig.containerRootURL()
        self.init(containerDir: root, accessGroup: AppGroupConfig.keychainAccessGroup)
    }

    public var deviceAuthAvailable: Bool {
        let context = LAContext()
        var error: NSError?
        return context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error)
    }

    public var strongBiometryAvailable: Bool {
        let context = LAContext()
        var error: NSError?
        return context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
    }

    public var hasStoredKey: Bool {
        (try? loadEnvelope()) != nil
    }

    public func createDeviceKey(
        requireCurrentBiometry: Bool,
        reason: String = "Protect Dern keys on this device"
    ) async throws -> StagedDeviceKey {
        if requireCurrentBiometry && !strongBiometryAvailable {
            throw SecureEnclaveError.biometryUnavailable(
                "Enable Face ID or Touch ID before requiring current biometry."
            )
        }
        let context = LAContext()
        context.localizedReason = reason
        var authError: NSError?
        let useBiometryCurrentSet = requireCurrentBiometry
        let policy: LAPolicy = useBiometryCurrentSet
            ? .deviceOwnerAuthenticationWithBiometrics
            : .deviceOwnerAuthentication
        guard context.canEvaluatePolicy(policy, error: &authError) else {
            throw SecureEnclaveError.biometryUnavailable(
                authError?.localizedDescription ?? "Enable Face ID, Touch ID, or a device passcode."
            )
        }

        // Authenticate user presence before generating and sealing the key.
        try await evaluateContext(context, policy: policy, reason: reason)

        var rawKey = Data(count: 32)
        let rngStatus = rawKey.withUnsafeMutableBytes { buf -> OSStatus in
            guard let base = buf.baseAddress else { return errSecParam }
            return SecRandomCopyBytes(kSecRandomDefault, 32, base)
        }
        guard rngStatus == errSecSuccess else {
            throw SecureEnclaveError.encryptionFailed("CSPRNG failure (\(rngStatus))")
        }

        let newTag = Self.keyTagPrefix + UUID().uuidString
        let flags: SecAccessControlCreateFlags = useBiometryCurrentSet
            ? [.privateKeyUsage, .biometryCurrentSet]
            : [.privateKeyUsage, .userPresence]

        var aclError: Unmanaged<CFError>?
        guard let accessControl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            flags,
            &aclError
        ) else {
            let status = aclError.map { $0.takeRetainedValue() as Error as NSError }?.code ?? Int(errSecParam)
            throw SecureEnclaveError.accessControlCreationFailed(OSStatus(status))
        }

        do {
            let (privateKey, usesSecureEnclave) = try createPrivateKey(
                tag: newTag,
                accessControl: accessControl
            )
            guard let publicKey = SecKeyCopyPublicKey(privateKey) else {
                throw SecureEnclaveError.encryptionFailed("Missing public key half")
            }
            let algorithm: SecKeyAlgorithm = .eciesEncryptionCofactorVariableIVX963SHA256AESGCM
            guard SecKeyIsAlgorithmSupported(publicKey, .encrypt, algorithm) else {
                throw SecureEnclaveError.encryptionFailed("ECIES encryption algorithm unsupported")
            }
            var encError: Unmanaged<CFError>?
            guard let sealedData = SecKeyCreateEncryptedData(
                publicKey,
                algorithm,
                rawKey as CFData,
                &encError
            ) as Data? else {
                let desc = encError?.takeRetainedValue().localizedDescription ?? "unknown error"
                throw SecureEnclaveError.encryptionFailed(desc)
            }

            let envelope = WrappedDeviceKeyEnvelope(
                keyTag: newTag,
                biometryCurrentSetOnly: useBiometryCurrentSet,
                usesSecureEnclave: usesSecureEnclave,
                sealedKey: sealedData
            )
            let encoded = try JSONEncoder().encode(envelope)
            let stagedURL = envelopeURL().appendingPathExtension("tmp")
            try AppGroupConfig.writeProtectedFile(encoded, to: stagedURL, fileManager: fileManager)

            let previousTag = (try? loadEnvelope())?.keyTag
            let targetURL = envelopeURL()
            let keyTagToCommit = newTag
            let group = accessGroup

            return StagedDeviceKey(
                keyData: rawKey,
                biometryCurrentSetOnly: useBiometryCurrentSet,
                onCommit: { [self] in
                    if self.fileManager.fileExists(atPath: targetURL.path) {
                        _ = try self.fileManager.replaceItemAt(targetURL, withItemAt: stagedURL)
                    } else {
                        try self.fileManager.moveItem(at: stagedURL, to: targetURL)
                    }
                    try AppGroupConfig.ensureProtectedDirectory(
                        targetURL.deletingLastPathComponent(),
                        fileManager: self.fileManager
                    )
                    // Last: the file already holds the new envelope should
                    // the Keychain drop the old one and refuse this one.
                    try Self.saveEnvelopeToKeychain(encoded, accessGroup: group)
                    if let old = previousTag, old != keyTagToCommit {
                        Self.deletePrivateKey(tag: old, accessGroup: group)
                    }
                },
                onRollback: { [self] in
                    try? self.fileManager.removeItem(at: stagedURL)
                    Self.deletePrivateKey(tag: keyTagToCommit, accessGroup: group)
                }
            )
        } catch {
            rawKey.resetBytes(in: 0..<rawKey.count)
            Self.deletePrivateKey(tag: newTag, accessGroup: accessGroup)
            throw error
        }
    }

    public func unwrapDeviceKey(reason: String = "Unlock Dern") async throws -> Data {
        let envelope = try loadEnvelope()
        let context = LAContext()
        context.localizedReason = reason
        if envelope.biometryCurrentSetOnly {
            context.localizedFallbackTitle = ""
        }

        let policy: LAPolicy = envelope.biometryCurrentSetOnly
            ? .deviceOwnerAuthenticationWithBiometrics
            : .deviceOwnerAuthentication
        try await evaluateContext(context, policy: policy, reason: reason)

        guard let privateKey = fetchPrivateKey(tag: envelope.keyTag, authContext: context) else {
            if envelope.biometryCurrentSetOnly {
                throw SecureEnclaveError.biometryInvalidated
            }
            throw SecureEnclaveError.keyNotFound
        }

        let algorithm: SecKeyAlgorithm = .eciesEncryptionCofactorVariableIVX963SHA256AESGCM
        var decError: Unmanaged<CFError>?
        guard let unwrapped = SecKeyCreateDecryptedData(
            privateKey,
            algorithm,
            envelope.sealedKey as CFData,
            &decError
        ) as Data? else {
            let err = decError.map { $0.takeRetainedValue() as Error as NSError }
            if err?.code == Int(errSecAuthFailed) && envelope.biometryCurrentSetOnly {
                throw SecureEnclaveError.biometryInvalidated
            }
            throw SecureEnclaveError.decryptionFailed(err?.localizedDescription ?? "Keychain decryption failed")
        }
        return unwrapped
    }

    /// Performs a fresh hardware-backed `LAContext` + Secure Enclave ECDSA signing
    /// operation for WebAuthn passkey registration/assertion (`UV=1`).
    public func verifyUserForPasskeyCeremony(reason: String, challenge: Data) async throws -> Bool {
        guard deviceAuthAvailable else { return false }
        let context = LAContext()
        context.localizedReason = reason
        try await evaluateContext(context, policy: .deviceOwnerAuthentication, reason: reason)

        let uvKey = try ensurePasskeyUVKey(authContext: context)
        let digest = Data(SHA256.hash(data: challenge))
        var signError: Unmanaged<CFError>?
        guard let signature = SecKeyCreateSignature(
            uvKey,
            .ecdsaSignatureDigestX962SHA256,
            digest as CFData,
            &signError
        ) as Data? else {
            let detail = signError?.takeRetainedValue().localizedDescription ?? "signature rejected"
            throw SecureEnclaveError.userVerificationFailed(detail)
        }
        return !signature.isEmpty
    }

    public func deleteStoredKey() {
        if let envelope = try? loadEnvelope() {
            Self.deletePrivateKey(tag: envelope.keyTag, accessGroup: accessGroup)
        }
        Self.deletePrivateKey(tag: Self.uvKeyTag, accessGroup: accessGroup)
        Self.deleteEnvelopeFromKeychain(accessGroup: accessGroup)
        try? fileManager.removeItem(at: envelopeURL())
    }

    // MARK: - Private Keychain & Secure Enclave Helpers

    private func envelopeURL() -> URL {
        containerDir.appendingPathComponent(Self.envelopeFileName, isDirectory: false)
    }

    private func loadEnvelope() throws -> WrappedDeviceKeyEnvelope {
        if let kcData = Self.loadEnvelopeFromKeychain(accessGroup: accessGroup),
           let decoded = try? JSONDecoder().decode(WrappedDeviceKeyEnvelope.self, from: kcData) {
            return decoded
        }
        let url = envelopeURL()
        guard fileManager.fileExists(atPath: url.path) else {
            throw SecureEnclaveError.keyNotFound
        }
        let raw = try Data(contentsOf: url)
        guard let decoded = try? JSONDecoder().decode(WrappedDeviceKeyEnvelope.self, from: raw) else {
            throw SecureEnclaveError.invalidEnvelope
        }
        return decoded
    }

    private func createPrivateKey(tag: String, accessControl: SecAccessControl) throws -> (SecKey, Bool) {
        Self.deletePrivateKey(tag: tag, accessGroup: accessGroup)
        guard let tagData = tag.data(using: .utf8) else {
            throw SecureEnclaveError.keyGenerationFailed(errSecParam)
        }

        var privateAttrs: [String: Any] = [
            kSecAttrIsPermanent as String: true,
            kSecAttrApplicationTag as String: tagData,
            kSecAttrAccessControl as String: accessControl,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        ]
        if let accessGroup {
            privateAttrs[kSecAttrAccessGroup as String] = accessGroup
        }

        var enclaveAttrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecPrivateKeyAttrs as String: privateAttrs,
        ]
        if let accessGroup {
            enclaveAttrs[kSecAttrAccessGroup as String] = accessGroup
        }

        var cfError: Unmanaged<CFError>?
        if let key = SecKeyCreateRandomKey(enclaveAttrs as CFDictionary, &cfError) {
            return (key, true)
        }

        #if targetEnvironment(simulator)
        // iOS Simulator instances without Secure Enclave HAL fallback to
        // non-synchronizable Keychain EC keys protected by the same ACL.
        var simAttrs = enclaveAttrs
        simAttrs.removeValue(forKey: kSecAttrTokenID as String)
        var simError: Unmanaged<CFError>?
        if let simKey = SecKeyCreateRandomKey(simAttrs as CFDictionary, &simError) {
            return (simKey, false)
        }
        let code = simError.map { $0.takeRetainedValue() as Error as NSError }?.code ?? Int(errSecInternalError)
        throw SecureEnclaveError.keyGenerationFailed(OSStatus(code))
        #else
        let code = cfError.map { $0.takeRetainedValue() as Error as NSError }?.code ?? Int(errSecInternalError)
        throw SecureEnclaveError.keyGenerationFailed(OSStatus(code))
        #endif
    }

    private func fetchPrivateKey(tag: String, authContext: LAContext?) -> SecKey? {
        guard let tagData = tag.data(using: .utf8) else { return nil }
        var query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrApplicationTag as String: tagData,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnRef as String: true,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        if let authContext {
            query[kSecUseAuthenticationContext as String] = authContext
        }
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess, let ref = item else {
            return nil
        }
        // CoreFoundation type check before casting to SecKey.
        guard CFGetTypeID(ref) == SecKeyGetTypeID() else {
            return nil
        }
        return unsafeDowncast(ref, to: SecKey.self)
    }

    private func ensurePasskeyUVKey(authContext: LAContext) throws -> SecKey {
        if let existing = fetchPrivateKey(tag: Self.uvKeyTag, authContext: authContext) {
            return existing
        }
        var aclError: Unmanaged<CFError>?
        guard let accessControl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .userPresence],
            &aclError
        ) else {
            let status = aclError.map { $0.takeRetainedValue() as Error as NSError }?.code ?? Int(errSecParam)
            throw SecureEnclaveError.accessControlCreationFailed(OSStatus(status))
        }
        let (created, _) = try createPrivateKey(tag: Self.uvKeyTag, accessControl: accessControl)
        return created
    }

    private func evaluateContext(_ context: LAContext, policy: LAPolicy, reason: String) async throws {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            context.evaluatePolicy(policy, localizedReason: reason) { ok, err in
                if ok {
                    cont.resume()
                } else {
                    cont.resume(
                        throwing: SecureEnclaveError.userVerificationFailed(
                            err?.localizedDescription ?? "Authentication cancelled"
                        )
                    )
                }
            }
        }
    }

    private static func deletePrivateKey(tag: String, accessGroup: String?) {
        guard let tagData = tag.data(using: .utf8) else { return }
        var query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: tagData,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        SecItemDelete(query as CFDictionary)
    }

    private static func saveEnvelopeToKeychain(_ data: Data, accessGroup: String?) throws {
        deleteEnvelopeFromKeychain(accessGroup: accessGroup)
        var attrs: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: envelopeKeychainService,
            kSecAttrAccount as String: envelopeKeychainAccount,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecValueData as String: data,
        ]
        if let accessGroup {
            attrs[kSecAttrAccessGroup as String] = accessGroup
        }
        let status = SecItemAdd(attrs as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw SecureEnclaveError.encryptionFailed("Keychain save failed (\(status))")
        }
    }

    private static func loadEnvelopeFromKeychain(accessGroup: String?) -> Data? {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: envelopeKeychainService,
            kSecAttrAccount as String: envelopeKeychainAccount,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnData as String: true,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess else {
            return nil
        }
        return item as? Data
    }

    private static func deleteEnvelopeFromKeychain(accessGroup: String?) {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: envelopeKeychainService,
            kSecAttrAccount as String: envelopeKeychainAccount,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        SecItemDelete(query as CFDictionary)
    }
}
