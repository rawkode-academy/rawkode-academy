#if canImport(DernKit)
@testable import DernKit
#else
@testable import DernSupport
#endif
import XCTest

final class FieldSecrecyTests: XCTestCase {
    func testCreditCardNumberWithoutSpecIsSecret() {
        XCTAssertTrue(FieldSecrecy.isSecret(key: "number", specSecret: nil, kind: "#CreditCard"))
    }

    func testUnknownAndSensitiveKeysWithoutSpecAreSecret() {
        let keys = [
            "number",
            "cvc",
            "answer",
            "mnemonic",
            "iban",
            "accountNumber",
            "recoveryCodes",
            "DATABASE_URL",
            "pin",
            "",
            "Notes",
        ]
        for key in keys {
            XCTAssertTrue(FieldSecrecy.isSecret(key: key, specSecret: nil), "\(key) must be secret")
        }
    }

    func testAllowlistedKeysWithoutSpecAreNotSecret() {
        for key in ["username", "email", "url", "holder", "expiry", "Username", "EMAIL", "rpId", "rpName"] {
            XCTAssertFalse(FieldSecrecy.isSecret(key: key, specSecret: nil), "\(key) must not be secret")
        }
    }

    func testAllowlistMatchesTheRustFixture() throws {
        // Written by `secret_allowlist_fixture_is_current` in
        // crates/dern-mobile/src/items.rs, which fails when it is stale.
        let fixture = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Fixtures")
            .appendingPathComponent("secret-allowlist.json")
        let data = try Data(contentsOf: fixture)
        let decoded = try JSONDecoder().decode(SecretAllowlistFixture.self, from: data)
        XCTAssertEqual(FieldSecrecy.nonSecretKeys, Set(decoded.nonSecretKeys))
        XCTAssertEqual(FieldSecrecy.nonSecretKeys.count, decoded.nonSecretKeys.count)
    }

    func testPasskeyPrivateKeysAreNeverRevealable() {
        XCTAssertTrue(FieldSecrecy.isUnrevealable(key: "privateKey", kind: "#Passkey"))
        XCTAssertTrue(FieldSecrecy.isUnrevealable(key: "PRIVATEKEY", kind: "#Passkey"))
        XCTAssertTrue(FieldSecrecy.isUnrevealable(key: "privateKey", kind: "#Login", sectionTitle: "Passkey"))
        XCTAssertTrue(FieldSecrecy.isUnrevealable(key: "privateKey", kind: "#Passkey", sectionTitle: "Extra"))
        XCTAssertFalse(FieldSecrecy.isUnrevealable(key: "privateKey", kind: "#Login"))
        XCTAssertFalse(FieldSecrecy.isUnrevealable(key: "privateKey", kind: "#Login", sectionTitle: "Other"))
        XCTAssertFalse(FieldSecrecy.isUnrevealable(key: "credentialId", kind: "#Passkey"))
        XCTAssertFalse(FieldSecrecy.isUnrevealable(key: "rpId", kind: "#Passkey"))
    }

    func testSpecOverridesTheAllowlist() {
        XCTAssertFalse(FieldSecrecy.isSecret(key: "number", specSecret: false, kind: "#CreditCard"))
        XCTAssertTrue(FieldSecrecy.isSecret(key: "username", specSecret: true, kind: "#Login"))
        XCTAssertTrue(FieldSecrecy.isSecret(key: "password", specSecret: true, kind: "#Login"))
    }

    func testDerivedFieldsAreSecretWhateverTheSpecSays() {
        XCTAssertTrue(FieldSecrecy.isSecret(key: "url", specSecret: false, derived: true, kind: "#Database"))
        XCTAssertTrue(FieldSecrecy.isSecret(key: "url", specSecret: nil, derived: true, kind: "#Database"))
    }

    func testEveryEnvironmentValueIsSecret() {
        for key in ["AWS_REGION", "HOST", "port", "url", "DATABASE_URL"] {
            XCTAssertTrue(FieldSecrecy.isSecret(key: key, specSecret: nil, kind: "#Env"), "\(key) must be secret")
        }
    }

    func testCustomSectionFields() {
        XCTAssertTrue(FieldSecrecy.isSecret(key: "website", specSecret: nil, customKind: "concealed"))
        XCTAssertTrue(FieldSecrecy.isSecret(key: "url", specSecret: nil, customKind: "totp"))
        XCTAssertTrue(FieldSecrecy.isSecret(key: "Security answer", specSecret: nil, customKind: "text"))
        XCTAssertFalse(FieldSecrecy.isSecret(key: "Website", specSecret: nil, customKind: "url"))
    }

    func testOnlyAsciiLettersAreFoldedLikeRust() {
        // U+212A KELVIN SIGN lowercases to "k" in Unicode but not in Rust's
        // to_ascii_lowercase, so "\u{212A}ind" is not the allowlisted "kind".
        XCTAssertTrue(FieldSecrecy.isSecret(key: "\u{212A}ind", specSecret: nil))
        XCTAssertFalse(FieldSecrecy.isSecret(key: "KIND", specSecret: nil))
    }
}

private struct SecretAllowlistFixture: Decodable {
    let nonSecretKeys: [String]
}
