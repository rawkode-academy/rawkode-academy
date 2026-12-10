import Foundation

/// Shared App Group, Keychain Access Group, and private storage paths used
/// by both the Dern iOS app and the AutoFill Credential Provider extension.
public enum AppGroupConfig {
    public static let defaultAppGroupIdentifier = "group.academy.rawkode.dern"
    public static let defaultKeychainAccessGroupSuffix = "academy.rawkode.dern.shared"

    public static var appGroupIdentifier: String {
        if let override = Bundle.main.object(forInfoDictionaryKey: "DernAppGroupIdentifier") as? String,
           !override.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return override.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return defaultAppGroupIdentifier
    }

    /// Optional Keychain Access Group read from Info.plist (`DernKeychainAccessGroup`).
    /// Returns `nil` in unsigned or unit-test environments so Keychain queries
    /// degrade cleanly to the process's default entitlement group.
    public static var keychainAccessGroup: String? {
        guard let raw = Bundle.main.object(forInfoDictionaryKey: "DernKeychainAccessGroup") as? String else {
            return nil
        }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("$(") else {
            return nil
        }
        return trimmed
    }

    /// Returns the shared container root directory protected with
    /// `NSFileProtectionCompleteUnlessOpen` and excluded from iCloud/iTunes backup.
    public static func containerRootURL(fileManager: FileManager = .default) throws -> URL {
        let baseURL: URL
        if let groupURL = fileManager.containerURL(forSecurityApplicationGroupIdentifier: appGroupIdentifier) {
            baseURL = groupURL
        } else {
            baseURL = try fileManager.url(
                for: .applicationSupportDirectory,
                in: .userDomainMask,
                appropriateFor: nil,
                create: true
            )
        }
        let root = baseURL.appendingPathComponent("dern-shared", isDirectory: true)
        try ensureProtectedDirectory(root, fileManager: fileManager)
        return root
    }

    /// Shared Rust `DernClient` home directory holding `keyring.json` and the
    /// AEGIS-256 + column-AEAD `TursoTrustStore` database.
    public static func vaultHomeURL(fileManager: FileManager = .default) throws -> URL {
        let dir = try containerRootURL(fileManager: fileManager)
            .appendingPathComponent("vault", isDirectory: true)
        try ensureProtectedDirectory(dir, fileManager: fileManager)
        return dir
    }

    /// Applies `NSFileProtectionCompleteUnlessOpen` and excludes `url` from device backups.
    public static func ensureProtectedDirectory(_ url: URL, fileManager: FileManager = .default) throws {
        if !fileManager.fileExists(atPath: url.path) {
            try fileManager.createDirectory(
                at: url,
                withIntermediateDirectories: true,
                attributes: [.protectionKey: FileProtectionType.completeUnlessOpen]
            )
        } else {
            try? fileManager.setAttributes(
                [.protectionKey: FileProtectionType.completeUnlessOpen],
                ofItemAtPath: url.path
            )
        }
        var mutableURL = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? mutableURL.setResourceValues(values)
    }

    /// Writes `data` atomically with `NSFileProtectionCompleteUnlessOpen` and excludes from backup.
    public static func writeProtectedFile(_ data: Data, to url: URL, fileManager: FileManager = .default) throws {
        let parent = url.deletingLastPathComponent()
        try ensureProtectedDirectory(parent, fileManager: fileManager)
        try data.write(to: url, options: [.atomic, .completeFileProtectionUnlessOpen])
        var mutableURL = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? mutableURL.setResourceValues(values)
    }

    /// Pins temporary/cache environment variables inside app-private storage as
    /// defense in depth alongside `dern-cue-bridge`'s pure in-memory evaluation.
    public static func hardenEnvironment(fileManager: FileManager = .default) {
        let cache = fileManager.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? fileManager.temporaryDirectory
        let cueCache = cache.appendingPathComponent("cue", isDirectory: true)
        let configDir = (try? containerRootURL(fileManager: fileManager)
            .appendingPathComponent("config", isDirectory: true))
            ?? cache.appendingPathComponent("config", isDirectory: true)
        try? ensureProtectedDirectory(cueCache, fileManager: fileManager)
        try? ensureProtectedDirectory(configDir, fileManager: fileManager)

        setenv("TMPDIR", fileManager.temporaryDirectory.path, 1)
        setenv("XDG_CACHE_HOME", cache.path, 1)
        setenv("XDG_CONFIG_HOME", configDir.path, 1)
        setenv("CUE_CACHE_DIR", cueCache.path, 1)
    }
}
