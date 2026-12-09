import Foundation

/// Shared formatting, error mapping, and base64url helpers over `dern_mobile`.
public enum DernBridge {
    /// Extracts a plain-language user message from a UniFFI `DernError` or Swift `Error`.
    public static func message(of error: Error) -> String {
        #if canImport(dern_mobileFFI)
        if let dernError = error as? DernError {
            switch dernError {
            case .Failed(let reason):
                return reason
            case .SessionExpired(let reason):
                return reason
            }
        }
        #endif
        return error.localizedDescription
    }

    /// Returns `true` when the error indicates the PDS OAuth refresh token expired or was revoked.
    public static func isSessionExpired(_ error: Error) -> Bool {
        #if canImport(dern_mobileFFI)
        if case .SessionExpired = error as? DernError {
            return true
        }
        #endif
        return false
    }

    /// Best-effort classification of transient offline transport errors so edits
    /// can be queued in the encrypted Outbox cleanly.
    public static func isOfflineNetworkError(_ error: Error) -> Bool {
        let lower = message(of: error).lowercased()
        let indicators = [
            "network",
            "timed out",
            "timeout",
            "connection",
            "dns",
            "unreachable",
            "offline",
            "could not connect",
            "failed to lookup",
            "broken pipe",
            "reset by peer",
        ]
        return indicators.contains { lower.contains($0) }
    }

    /// Formats a 64-hex fingerprint into uppercase 4-character blocks (4 blocks per line)
    /// for out-of-band voice/in-person verification.
    public static func groupFingerprint(_ fingerprint: String) -> String {
        let cleaned = fingerprint
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .uppercased()
        var blocks: [String] = []
        var idx = cleaned.startIndex
        while idx < cleaned.endIndex {
            let end = cleaned.index(idx, offsetBy: 4, limitedBy: cleaned.endIndex) ?? cleaned.endIndex
            blocks.append(String(cleaned[idx..<end]))
            idx = end
        }
        var lines: [String] = []
        for start in stride(from: 0, to: blocks.count, by: 4) {
            let end = min(start + 4, blocks.count)
            lines.append(blocks[start..<end].joined(separator: " "))
        }
        return lines.joined(separator: "\n")
    }

    /// Formats a CUE kind such as `#Login` as `Login`.
    public static func kindLabel(_ kind: String) -> String {
        let trimmed = kind.hasPrefix("#") ? String(kind.dropFirst()) : kind
        return trimmed.isEmpty ? kind : trimmed
    }

    /// Formats a Unix epoch timestamp (seconds) into the user's locale date/time.
    public static func formatUnixSeconds(_ seconds: UInt64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(seconds))
        return date.formatted(date: .abbreviated, time: .shortened)
    }
}

public extension Data {
    /// Decodes an unpadded or padded URL-safe Base64 string.
    init?(base64URLEncoded string: String) {
        var standard = string
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = standard.count % 4
        if remainder > 0 {
            standard.append(String(repeating: "=", count: 4 - remainder))
        }
        self.init(base64Encoded: standard)
    }

    /// Encodes `self` as unpadded URL-safe Base64 (RFC 4648 §5).
    func base64URLEncodedString() -> String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}
