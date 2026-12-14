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

    func testAllowlistMatchesDernMobile() {
        // Mirrors `is_secret_field_key` in crates/dern-mobile/src/items.rs.
        XCTAssertEqual(
            FieldSecrecy.nonSecretKeys,
            [
                "username", "email", "user", "url", "website", "host", "hostname", "port", "database",
                "name", "tags", "favorite", "archived", "kind", "holder", "expiry", "rpid", "rpname",
            ]
        )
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
