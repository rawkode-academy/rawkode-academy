import AuthenticationServices
#if canImport(DernKit)
@testable import DernKit
#else
@testable import DernSupport
#endif
import XCTest

private final class MockPasteboardWriter: PasteboardWriting, @unchecked Sendable {
    struct Entry {
        let value: String
        let localOnly: Bool
        let expirationDate: Date?
    }

    private let lock = NSLock()
    var lastEntry: Entry?
    var clearCount = 0

    func setPlainText(_ value: String, localOnly: Bool, expirationDate: Date?) {
        lock.lock()
        defer { lock.unlock() }
        lastEntry = Entry(value: value, localOnly: localOnly, expirationDate: expirationDate)
    }

    func currentPlainText() -> String? {
        lock.lock()
        defer { lock.unlock() }
        return lastEntry?.value
    }

    func clear() {
        lock.lock()
        defer { lock.unlock() }
        lastEntry = nil
        clearCount += 1
    }
}

final class DernKitTests: XCTestCase {
    func testCredentialRecordLocatorRoundTripsWithoutSecrets() throws {
        let locator = CredentialRecordLocator(
            kind: "pk",
            vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal",
            item: "item-123",
            credentialIdB64: "Y3JlZC0x"
        )
        let encoded = try XCTUnwrap(locator.encode())
        XCTAssertFalse(encoded.contains("="))
        let decoded = CredentialRecordLocator.decode(encoded)
        XCTAssertEqual(decoded, locator)
    }

    func testCredentialServiceMatcherPreservesSchemePortsAndDefaultsDomainToHttps() {
        let domainTarget = CredentialServiceMatcher.webTarget(identifier: "github.com", isURL: false)
        XCTAssertEqual(domainTarget, CredentialServiceMatcher.WebTarget(domain: "github.com", scheme: "https"))

        let portTarget = CredentialServiceMatcher.webTarget(identifier: "https://app.example.net:8443/login", isURL: true)
        XCTAssertEqual(portTarget, CredentialServiceMatcher.WebTarget(domain: "app.example.net:8443", scheme: "https"))

        let httpTarget = CredentialServiceMatcher.webTarget(identifier: "http://localhost:8080/oauth", isURL: true)
        XCTAssertEqual(httpTarget, CredentialServiceMatcher.WebTarget(domain: "localhost:8080", scheme: "http"))

        let svc = ASCredentialServiceIdentifier(identifier: "accounts.google.com", type: .domain)
        let targets = CredentialServiceMatcher.webTargets(from: [svc])
        XCTAssertEqual(targets, [CredentialServiceMatcher.WebTarget(domain: "accounts.google.com", scheme: "https")])
    }

    func testQuickTypeRegistersOnlyDomainModeURLs() {
        // A primary URL copied from a host binding keeps the narrower mode.
        XCTAssertEqual(
            CredentialServiceMatcher.quickTypeURLs(
                primaryURL: "https://auth.example.com/login",
                bindings: [(url: "https://auth.example.com", mode: "host")]
            ),
            []
        )
        // Never, exact, startsWith and unknown modes are not registered.
        XCTAssertEqual(
            CredentialServiceMatcher.quickTypeURLs(
                primaryURL: nil,
                bindings: [
                    (url: "https://never.example.com", mode: "never"),
                    (url: "https://exact.example.com/a", mode: "exact"),
                    (url: "https://prefix.example.com/a", mode: "startsWith"),
                    (url: "https://odd.example.com", mode: "regex"),
                    (url: "https://corp.example.org", mode: "domain"),
                ]
            ),
            ["https://corp.example.org"]
        )
        // An explicit default port names the same origin as an omitted one.
        XCTAssertEqual(
            CredentialServiceMatcher.quickTypeURLs(
                primaryURL: "https://a.example.com",
                bindings: [(url: "https://a.example.com:443", mode: "host")]
            ),
            []
        )
        XCTAssertEqual(
            CredentialServiceMatcher.quickTypeURLs(
                primaryURL: "http://a.example.com:80/login",
                bindings: [(url: "http://a.example.com", mode: "exact")]
            ),
            []
        )
        // A different port is a different origin.
        XCTAssertEqual(
            CredentialServiceMatcher.quickTypeURLs(
                primaryURL: "https://a.example.com",
                bindings: [(url: "https://a.example.com:8443", mode: "host")]
            ),
            ["https://a.example.com"]
        )
        // A primary URL that no binding names is still registered.
        XCTAssertEqual(
            CredentialServiceMatcher.quickTypeURLs(
                primaryURL: "https://github.com",
                bindings: [(url: "https://api.github.com", mode: "host")]
            ),
            ["https://github.com"]
        )
    }

    func testAppGroupSessionStoreExcludesSecretsAndTracksAutoLock() throws {
        let tmp = FileManager.default.temporaryDirectory
            .appendingPathComponent("dern-ios-test-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tmp) }
        try AppGroupConfig.ensureProtectedDirectory(tmp)

        let store = AppGroupSessionStore(containerDir: tmp)
        let saved = try store.update { state in
            state.autoLockTimeoutSeconds = 120
            state.lockOnBackground = true
            state.lastActiveAccountDid = "did:plc:alice"
            state.syncedPasswordCount = 4
            state.syncedPasskeyCount = 2
            state.syncedTotpCount = 1
        }
        XCTAssertEqual(saved.autoLockTimeoutSeconds, 120)
        XCTAssertEqual(store.load().lastActiveAccountDid, "did:plc:alice")

        let bgTime = Date(timeIntervalSince1970: 1_000_000)
        store.markBackgrounded(now: bgTime)
        XCTAssertFalse(store.isAutoLockExpired(now: bgTime.addingTimeInterval(60)))
        XCTAssertTrue(store.isAutoLockExpired(now: bgTime.addingTimeInterval(120)))

        store.clearBackgrounded()
        XCTAssertFalse(store.isAutoLockExpired(now: bgTime.addingTimeInterval(500)))

        let jsonURL = tmp.appendingPathComponent("session-state.json")
        #if !targetEnvironment(simulator)
        // The simulator has no Data Protection and reports no protection
        // class, so this is checked on devices only.
        let attrs = try FileManager.default.attributesOfItem(atPath: jsonURL.path)
        XCTAssertEqual(attrs[.protectionKey] as? FileProtectionType, .completeUnlessOpen)
        #endif
    }

    func testClipboardManagerEnforcesLocalOnlyExpirationAndClearsOnLock() {
        let writer = MockPasteboardWriter()
        let clipboard = ClipboardManager(writer: writer)

        clipboard.copy("super-secret-password", sensitive: true, expirationSeconds: 60)
        XCTAssertEqual(writer.lastEntry?.value, "super-secret-password")
        XCTAssertEqual(writer.lastEntry?.localOnly, true)
        XCTAssertNotNil(writer.lastEntry?.expirationDate)
        let delta = writer.lastEntry?.expirationDate?.timeIntervalSinceNow ?? 0
        XCTAssertGreaterThan(delta, 50)
        XCTAssertLessThanOrEqual(delta, 61)

        clipboard.clearIfSensitive()
        XCTAssertNil(writer.lastEntry)
        XCTAssertEqual(writer.clearCount, 1)

        // Non-sensitive copies do not trigger local-only expiration wipe.
        clipboard.copy("https://github.com", sensitive: false)
        XCTAssertEqual(writer.lastEntry?.localOnly, false)
        XCTAssertNil(writer.lastEntry?.expirationDate)
        clipboard.clearIfSensitive()
        XCTAssertEqual(writer.lastEntry?.value, "https://github.com")
    }

    func testBridgeHelpersFormatFingerprintsKindsAndBase64Url() throws {
        let fp = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
        let grouped = DernBridge.groupFingerprint(fp)
        XCTAssertEqual(grouped.split(separator: "\n").count, 4)
        XCTAssertTrue(grouped.hasPrefix("ABCD EF01 2345 6789"))

        XCTAssertEqual(DernBridge.kindLabel("#Login"), "Login")
        XCTAssertEqual(DernBridge.kindLabel("#Passkey"), "Passkey")

        let bytes = Data([0x01, 0xFE, 0xFF, 0x20, 0x7A])
        let b64u = bytes.base64URLEncodedString()
        XCTAssertFalse(b64u.contains("="))
        XCTAssertFalse(b64u.contains("+"))
        XCTAssertFalse(b64u.contains("/"))
        XCTAssertEqual(Data(base64URLEncoded: b64u), bytes)
    }

    func testWrappedDeviceKeyEnvelopeRoundTrips() throws {
        let envelope = WrappedDeviceKeyEnvelope(
            keyTag: "academy.rawkode.dern.se.device-key.test",
            biometryCurrentSetOnly: true,
            usesSecureEnclave: true,
            sealedKey: Data([0x04, 0x11, 0x22, 0x33])
        )
        let encoded = try JSONEncoder().encode(envelope)
        let decoded = try JSONDecoder().decode(WrappedDeviceKeyEnvelope.self, from: encoded)
        XCTAssertEqual(decoded, envelope)
    }

    func testDidConfirmationMatchingRequiresExactTrimmedDid() {
        let target = "did:plc:alice000000000000000001"
        XCTAssertTrue(DernBridge.isDidConfirmationMatch(target, expectedDid: target))
        XCTAssertTrue(DernBridge.isDidConfirmationMatch("  \(target)\n ", expectedDid: target))
        XCTAssertFalse(DernBridge.isDidConfirmationMatch("", expectedDid: target))
        XCTAssertFalse(DernBridge.isDidConfirmationMatch("   ", expectedDid: ""))
        XCTAssertFalse(DernBridge.isDidConfirmationMatch("did:plc:alice", expectedDid: target))
        XCTAssertFalse(DernBridge.isDidConfirmationMatch(target.uppercased(), expectedDid: target))
    }

    func testPdsPurgeCompletionBannerFormatsInventoryTotals() {
        let msg = DernBridge.pdsPurgeCompletionBanner(
            did: "did:plc:alice000000000000000001",
            publicRecordCount: 4,
            ownedVaultSpaceCount: 2,
            pairingSpaceCount: 1,
            spaceRecordCount: 19
        )
        XCTAssertTrue(msg.contains("4 public record(s)"))
        XCTAssertTrue(msg.contains("3 owned space(s)"))
        XCTAssertTrue(msg.contains("19 space record(s)"))
        XCTAssertTrue(msg.contains("did:plc:alice000000000000000001"))
    }

    func testStagedDeviceKeyRecordsBiometryCurrentSetSetting() {
        let strict = StagedDeviceKey(
            keyData: Data(repeating: 1, count: 32),
            biometryCurrentSetOnly: true,
            onCommit: {},
            onRollback: {}
        )
        XCTAssertTrue(strict.biometryCurrentSetOnly)
        strict.rollback()

        let permissive = StagedDeviceKey(
            keyData: Data(repeating: 2, count: 32),
            onCommit: {},
            onRollback: {}
        )
        XCTAssertFalse(permissive.biometryCurrentSetOnly)
        permissive.rollback()
    }
}
