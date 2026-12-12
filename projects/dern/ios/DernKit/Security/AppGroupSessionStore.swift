import Foundation

/// Non-secret session policy and AutoFill index diagnostics shared between the
/// main app and the Credential Provider extension under
/// `NSFileProtectionCompleteUnlessOpen`.
///
/// Never stores passwords, keys, TOTP secrets, account recovery material, or plaintext item values.
public struct AppGroupSessionState: Codable, Equatable, Sendable {
    public var autoLockTimeoutSeconds: TimeInterval
    public var lockOnBackground: Bool
    public var requireCurrentBiometry: Bool
    public var clipboardExpirationSeconds: TimeInterval
    public var lastActiveAccountDid: String?
    public var backgroundedAtUnix: TimeInterval?
    public var lastCredentialSyncUnix: TimeInterval?
    public var syncedPasswordCount: Int
    public var syncedPasskeyCount: Int
    public var syncedTotpCount: Int

    public init(
        autoLockTimeoutSeconds: TimeInterval = 300,
        lockOnBackground: Bool = true,
        requireCurrentBiometry: Bool = false,
        clipboardExpirationSeconds: TimeInterval = 60,
        lastActiveAccountDid: String? = nil,
        backgroundedAtUnix: TimeInterval? = nil,
        lastCredentialSyncUnix: TimeInterval? = nil,
        syncedPasswordCount: Int = 0,
        syncedPasskeyCount: Int = 0,
        syncedTotpCount: Int = 0
    ) {
        self.autoLockTimeoutSeconds = autoLockTimeoutSeconds
        self.lockOnBackground = lockOnBackground
        self.requireCurrentBiometry = requireCurrentBiometry
        self.clipboardExpirationSeconds = clipboardExpirationSeconds
        self.lastActiveAccountDid = lastActiveAccountDid
        self.backgroundedAtUnix = backgroundedAtUnix
        self.lastCredentialSyncUnix = lastCredentialSyncUnix
        self.syncedPasswordCount = syncedPasswordCount
        self.syncedPasskeyCount = syncedPasskeyCount
        self.syncedTotpCount = syncedTotpCount
    }
}

/// Manages the non-secret `session-state.json` inside the protected App Group
/// container without touching `UserDefaults` for security state.
public final class AppGroupSessionStore: @unchecked Sendable {
    private static let fileName = "session-state.json"
    private let fileURL: URL
    private let fileManager: FileManager
    private let lock = NSLock()

    public init(containerDir: URL, fileManager: FileManager = .default) {
        self.fileURL = containerDir.appendingPathComponent(Self.fileName, isDirectory: false)
        self.fileManager = fileManager
    }

    public convenience init() throws {
        let root = try AppGroupConfig.containerRootURL()
        self.init(containerDir: root)
    }

    public func load() -> AppGroupSessionState {
        lock.lock()
        defer { lock.unlock() }
        guard fileManager.fileExists(atPath: fileURL.path),
              let data = try? Data(contentsOf: fileURL),
              let decoded = try? JSONDecoder().decode(AppGroupSessionState.self, from: data) else {
            return AppGroupSessionState()
        }
        return decoded
    }

    public func save(_ state: AppGroupSessionState) throws {
        lock.lock()
        defer { lock.unlock() }
        let encoded = try JSONEncoder().encode(state)
        try AppGroupConfig.writeProtectedFile(encoded, to: fileURL, fileManager: fileManager)
    }

    @discardableResult
    public func update(_ transform: (inout AppGroupSessionState) -> Void) throws -> AppGroupSessionState {
        lock.lock()
        defer { lock.unlock() }
        var current: AppGroupSessionState
        if fileManager.fileExists(atPath: fileURL.path),
           let data = try? Data(contentsOf: fileURL),
           let decoded = try? JSONDecoder().decode(AppGroupSessionState.self, from: data) {
            current = decoded
        } else {
            current = AppGroupSessionState()
        }
        transform(&current)
        let encoded = try JSONEncoder().encode(current)
        try AppGroupConfig.writeProtectedFile(encoded, to: fileURL, fileManager: fileManager)
        return current
    }

    public func markBackgrounded(now: Date = Date()) {
        _ = try? update { $0.backgroundedAtUnix = now.timeIntervalSince1970 }
    }

    public func clearBackgrounded() {
        _ = try? update { $0.backgroundedAtUnix = nil }
    }

    /// Returns `true` when the recorded background timestamp has exceeded `autoLockTimeoutSeconds`.
    public func isAutoLockExpired(now: Date = Date()) -> Bool {
        let state = load()
        guard state.lockOnBackground else { return false }
        guard let backgroundedAt = state.backgroundedAtUnix else { return false }
        let timeout = max(0, state.autoLockTimeoutSeconds)
        return now.timeIntervalSince1970 - backgroundedAt >= timeout
    }

    public func wipe() {
        lock.lock()
        defer { lock.unlock() }
        try? fileManager.removeItem(at: fileURL)
    }
}
