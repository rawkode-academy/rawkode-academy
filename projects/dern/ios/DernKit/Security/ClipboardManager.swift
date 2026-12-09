import CryptoKit
import Foundation
import UniformTypeIdentifiers
#if canImport(UIKit)
import UIKit
#endif

/// Abstraction over system pasteboard for unit testing and iOS local-only expiration.
public protocol PasteboardWriting: Sendable {
    func setPlainText(_ value: String, localOnly: Bool, expirationDate: Date?)
    func currentPlainText() -> String?
    func clear()
}

#if canImport(UIKit)
public final class SystemPasteboardWriter: PasteboardWriting, @unchecked Sendable {
    public init() {}

    public func setPlainText(_ value: String, localOnly: Bool, expirationDate: Date?) {
        var options: [UIPasteboard.OptionsKey: Any] = [:]
        if localOnly {
            options[.localOnly] = true
        }
        if let expirationDate {
            options[.expirationDate] = expirationDate
        }
        UIPasteboard.general.setItems(
            [[UTType.plainText.identifier: value]],
            options: options
        )
    }

    public func currentPlainText() -> String? {
        UIPasteboard.general.string
    }

    public func clear() {
        UIPasteboard.general.items = []
    }
}
#endif

/// Copies secrets to `UIPasteboard` with `localOnly = true` (disabling Universal
/// Clipboard Handoff) and 60-second expiration, and clears immediately on lock.
public final class ClipboardManager: @unchecked Sendable {
    public static let defaultExpirationSeconds: TimeInterval = 60

    private let writer: PasteboardWriting
    private let lock = NSLock()
    private var sensitiveDigest: Data?
    private var clearTask: Task<Void, Never>?

    public init(writer: PasteboardWriting) {
        self.writer = writer
    }

    #if canImport(UIKit)
    public static let shared = ClipboardManager(writer: SystemPasteboardWriter())
    #endif

    public func copy(
        _ value: String,
        sensitive: Bool,
        expirationSeconds: TimeInterval = defaultExpirationSeconds
    ) {
        let ttl = max(5, expirationSeconds)
        let expiry = sensitive ? Date().addingTimeInterval(ttl) : nil
        writer.setPlainText(value, localOnly: sensitive, expirationDate: expiry)

        guard sensitive else { return }
        let digest = Data(SHA256.hash(data: Data(value.utf8)))
        lock.lock()
        sensitiveDigest = digest
        clearTask?.cancel()
        clearTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(ttl))
            guard !Task.isCancelled else { return }
            self?.clearIfSensitive()
        }
        lock.unlock()
    }

    /// Clears the pasteboard immediately if Dern placed a pending sensitive secret on it.
    public func clearIfSensitive() {
        lock.lock()
        let expected = sensitiveDigest
        sensitiveDigest = nil
        clearTask?.cancel()
        clearTask = nil
        lock.unlock()

        guard let expected else { return }
        if let current = writer.currentPlainText() {
            let currentDigest = Data(SHA256.hash(data: Data(current.utf8)))
            if currentDigest == expected {
                writer.clear()
            }
        } else {
            // Clear unconditionally when pasteboard string cannot be read back.
            writer.clear()
        }
    }
}
