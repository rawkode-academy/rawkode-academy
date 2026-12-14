import AuthenticationServices
import Foundation

/// Non-secret locator encoded into `ASCredentialIdentity.recordIdentifier`.
/// Never contains passwords, private keys, or TOTP seeds.
public struct CredentialRecordLocator: Codable, Equatable, Sendable {
    public let kind: String
    public let vault: String
    public let item: String
    public let credentialIdB64: String?

    public init(kind: String, vault: String, item: String, credentialIdB64: String? = nil) {
        self.kind = kind
        self.vault = vault
        self.item = item
        self.credentialIdB64 = credentialIdB64
    }

    public func encode() -> String? {
        guard let data = try? JSONEncoder().encode(self) else { return nil }
        return data.base64URLEncodedString()
    }

    public static func decode(_ raw: String?) -> CredentialRecordLocator? {
        guard let raw, let data = Data(base64URLEncoded: raw) else { return nil }
        return try? JSONDecoder().decode(CredentialRecordLocator.self, from: data)
    }
}

/// Pure service-identifier normalization & matching helpers shared by the host app,
/// AutoFill extension, and unit tests.
public enum CredentialServiceMatcher {
    public struct WebTarget: Equatable, Sendable {
        public let domain: String
        public let scheme: String

        public init(domain: String, scheme: String) {
            self.domain = domain
            self.scheme = scheme
        }
    }

    /// Extracts `(domain[:port], scheme)` pairs from iOS `ASCredentialServiceIdentifier` values.
    /// `.domain` identifiers default to `"https"` to prevent HTTP credential downgrades.
    public static func webTargets(from identifiers: [ASCredentialServiceIdentifier]) -> [WebTarget] {
        var out: [WebTarget] = []
        for service in identifiers {
            let trimmed = service.identifier.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { continue }
            switch service.type {
            case .domain:
                out.append(WebTarget(domain: trimmed, scheme: "https"))
            case .URL:
                if let comps = URLComponents(string: trimmed),
                   let host = comps.host,
                   let scheme = comps.scheme?.lowercased() {
                    let hostPort = comps.port.map { "\(host):\($0)" } ?? host
                    out.append(WebTarget(domain: hostPort, scheme: scheme))
                } else {
                    out.append(WebTarget(domain: trimmed, scheme: "https"))
                }
            @unknown default:
                out.append(WebTarget(domain: trimmed, scheme: "https"))
            }
        }
        return out
    }

    /// The URLs to register as QuickType `.URL` identities for one item.
    ///
    /// iOS matches a registered URL by its domain and completes the request
    /// from the record locator alone, so the binding's match mode is lost.
    /// Only domain-mode bindings, and a primary URL that no narrower binding
    /// names, are registered; host, exact, startsWith, never and unknown
    /// modes stay in the list flow, which applies them through Rust.
    public static func quickTypeURLs(
        primaryURL: String?,
        bindings: [(url: String, mode: String)]
    ) -> [String] {
        var out: [String] = []
        func add(_ raw: String) {
            if !raw.isEmpty, !out.contains(raw) {
                out.append(raw)
            }
        }
        let trimmedBindings = bindings.map {
            (
                url: $0.url.trimmingCharacters(in: .whitespacesAndNewlines),
                mode: $0.mode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            )
        }
        if let primary = primaryURL?.trimmingCharacters(in: .whitespacesAndNewlines),
           !primary.isEmpty,
           !trimmedBindings.contains(where: { !isDomainMode($0.mode) && sameURLOrOrigin($0.url, primary) }) {
            add(primary)
        }
        for binding in trimmedBindings where isDomainMode(binding.mode) {
            add(binding.url)
        }
        return out
    }

    private static func isDomainMode(_ mode: String) -> Bool {
        mode.isEmpty || mode == "domain"
    }

    /// Whether two URLs are equal or share a web origin, by the same rules as
    /// Rust's `parse_saved_origin`: an omitted port is the scheme's default,
    /// so `https://a.com` and `https://a.com:443` are one origin.
    private static func sameURLOrOrigin(_ lhs: String, _ rhs: String) -> Bool {
        if lhs == rhs { return true }
        guard let left = URLComponents(string: lhs),
              let right = URLComponents(string: rhs),
              let leftHost = left.host?.lowercased(),
              let rightHost = right.host?.lowercased(),
              let leftScheme = left.scheme?.lowercased(),
              let rightScheme = right.scheme?.lowercased() else {
            return false
        }
        return leftScheme == rightScheme && leftHost == rightHost &&
            effectivePort(left.port, scheme: leftScheme) == effectivePort(right.port, scheme: rightScheme)
    }

    private static func effectivePort(_ port: Int?, scheme: String) -> Int? {
        if let port { return port }
        switch scheme {
        case "https": return 443
        case "http": return 80
        default: return nil
        }
    }

    /// Converts an `ASCredentialServiceIdentifier` string and type into `(domain, scheme)`.
    public static func webTarget(identifier: String, isURL: Bool) -> WebTarget? {
        let trimmed = identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if !isURL {
            return WebTarget(domain: trimmed, scheme: "https")
        }
        guard let comps = URLComponents(string: trimmed),
              let host = comps.host,
              let scheme = comps.scheme?.lowercased() else {
            return nil
        }
        let hostPort = comps.port.map { "\(host):\($0)" } ?? host
        return WebTarget(domain: hostPort, scheme: scheme)
    }
}

#if canImport(dern_mobileFFI)
/// Synchronizes non-secret credential identities (passwords, passkeys, and TOTP)
/// into `ASCredentialIdentityStore` and provides PSL-safe matching via Rust.
public enum CredentialIdentitySync {
    public struct SyncStats: Sendable {
        public let passwordCount: Int
        public let passkeyCount: Int
        public let totpCount: Int
    }

    public static func matchingLogins(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        entries: [LoginEntry]
    ) -> [LoginEntry] {
        let targets = CredentialServiceMatcher.webTargets(from: serviceIdentifiers)
        guard !targets.isEmpty else { return [] }
        var seen = Set<String>()
        var result: [LoginEntry] = []
        for target in targets {
            let matched = autofillMatches(
                entries: entries,
                webDomain: target.domain,
                webScheme: target.scheme,
                appPackage: nil,
                appCertSha256s: []
            )
            for item in matched {
                let key = "\(item.vault)\n\(item.name)"
                if seen.insert(key).inserted {
                    result.append(item)
                }
            }
        }
        return result
    }

    public static func matchingTotpEntries(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        entries: [TotpEntry]
    ) -> [TotpEntry] {
        let targets = CredentialServiceMatcher.webTargets(from: serviceIdentifiers)
        guard !targets.isEmpty else { return [] }
        let synthetic = entries.map {
            LoginEntry(
                vault: $0.vault,
                vaultName: $0.vaultName,
                name: $0.name,
                username: $0.username,
                url: $0.url,
                urlBindings: $0.urlBindings
            )
        }
        let matched = matchingLogins(for: serviceIdentifiers, entries: synthetic)
        let allowedKeys = Set(matched.map { "\($0.vault)\n\($0.name)" })
        return entries.filter { allowedKeys.contains("\($0.vault)\n\($0.name)") }
    }

    /// Replaces `ASCredentialIdentityStore` entries with current non-secret summaries.
    @discardableResult
    public static func syncStore(
        logins: [LoginEntry],
        passkeys: [PasskeySummary],
        totpEntries: [TotpEntry]
    ) async -> SyncStats {
        let state = await ASCredentialIdentityStore.shared.state()
        guard state.isEnabled else {
            return SyncStats(passwordCount: 0, passkeyCount: 0, totpCount: 0)
        }

        var identities: [any ASCredentialIdentity] = []
        var pwCount = 0
        var pkCount = 0
        var totpCount = 0

        for login in logins {
            let recordId = CredentialRecordLocator(
                kind: "pw",
                vault: login.vault,
                item: login.name
            ).encode()
            let userLabel = login.username ?? login.name
            for service in serviceIdentifiers(primaryURL: login.url, bindings: login.urlBindings) {
                identities.append(
                    ASPasswordCredentialIdentity(
                        serviceIdentifier: service,
                        user: userLabel,
                        recordIdentifier: recordId
                    )
                )
                pwCount += 1
            }
        }

        if #available(iOS 17.0, *) {
            for pk in passkeys {
                guard let credID = Data(base64URLEncoded: pk.credentialIdB64),
                      let userHandle = Data(base64URLEncoded: pk.userHandleB64) else {
                    continue
                }
                let recordId = CredentialRecordLocator(
                    kind: "pk",
                    vault: pk.vault,
                    item: pk.itemId,
                    credentialIdB64: pk.credentialIdB64
                ).encode()
                identities.append(
                    ASPasskeyCredentialIdentity(
                        relyingPartyIdentifier: pk.rpId,
                        userName: pk.userName,
                        credentialID: credID,
                        userHandle: userHandle,
                        recordIdentifier: recordId
                    )
                )
                pkCount += 1
            }
        }

        if #available(iOS 18.0, *) {
            for totp in totpEntries {
                let recordId = CredentialRecordLocator(
                    kind: "totp",
                    vault: totp.vault,
                    item: totp.name
                ).encode()
                let label = [totp.name, totp.username ?? totp.vaultName]
                    .filter { !$0.isEmpty }
                    .joined(separator: " · ")
                for service in serviceIdentifiers(primaryURL: totp.url, bindings: totp.urlBindings) {
                    identities.append(
                        ASOneTimeCodeCredentialIdentity(
                            serviceIdentifier: service,
                            label: label,
                            recordIdentifier: recordId
                        )
                    )
                    totpCount += 1
                }
            }
        }

        do {
            try await ASCredentialIdentityStore.shared.replaceCredentialIdentities(identities)
        } catch {
            // Non-fatal: QuickType cache sync errors do not block vault operation.
        }
        return SyncStats(passwordCount: pwCount, passkeyCount: pkCount, totpCount: totpCount)
    }

    public static func clearStore() async {
        try? await ASCredentialIdentityStore.shared.removeAllCredentialIdentities()
    }

    private static func serviceIdentifiers(
        primaryURL: String?,
        bindings: [UrlBindingEntry]
    ) -> [ASCredentialServiceIdentifier] {
        let rawURLs = CredentialServiceMatcher.quickTypeURLs(
            primaryURL: primaryURL,
            bindings: bindings.map { (url: $0.url, mode: $0.mode) }
        )
        return rawURLs.compactMap { raw in
            guard let url = URL(string: raw),
                  let scheme = url.scheme?.lowercased(),
                  scheme == "https" || scheme == "http" else {
                return nil
            }
            return ASCredentialServiceIdentifier(identifier: raw, type: .URL)
        }
    }
}
#endif
