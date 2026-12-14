#if canImport(DernKit)
@testable import DernKit
#else
@testable import DernSupport
#endif
import XCTest

final class OAuthURLPolicyTests: XCTestCase {
    func testRejectsEverythingButHttpsWithAHost() {
        let rejected = [
            "http://bsky.social/oauth/authorize",
            "HTTP://bsky.social/oauth/authorize",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://user@bsky.social/oauth/authorize",
            "https://user:password@bsky.social/oauth/authorize",
            "https:///path",
            "dern-loopback-sentinel://callback",
            "",
            "not a url",
        ]
        for value in rejected {
            XCTAssertFalse(OAuthURLPolicy.isAllowed(value), "\(value) must be rejected")
            XCTAssertNil(OAuthURLPolicy.allowedURL(value))
        }
    }

    func testAcceptsHttpsSignInPages() {
        let value = "https://bsky.social/oauth/authorize?client_id=https%3A%2F%2Fdern.rawkode.academy&request_uri=urn%3Aietf%3Aparams"
        XCTAssertTrue(OAuthURLPolicy.isAllowed(value))
        XCTAssertEqual(OAuthURLPolicy.allowedURL(value)?.host, "bsky.social")
        XCTAssertTrue(OAuthURLPolicy.isAllowed("HTTPS://pds.example.com:8443/oauth/authorize"))
    }
}
