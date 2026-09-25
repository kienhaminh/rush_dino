import Foundation
import XCTest
@testable import RushDinoCore

final class SignerTests: XCTestCase {
    /// Vector computed independently with Python's `hmac`/`hashlib` over the
    /// path without its query, which the server does not sign.
    func testMatchesServerCanonicalForm() {
        let header = Signer.authorization(
            secret: Signer.decodeHex("00112233445566778899aabbccddeeff"),
            method: "POST",
            path: "/api/x?y=1",
            body: Data(#"{"a":1}"#.utf8),
            timestamp: 1_700_000_000,
            nonce: "abc123"
        )
        XCTAssertEqual(header, "HMAC-SHA256 1700000000.abc123.Ezz66uMYZQ5gsEeF4r_I9cPVuzAUsQgpaMCmNNaDu9A")
    }

    func testDefaultNonceIs32LowercaseHex() {
        let header = Signer.authorization(secret: Data([1]), method: "GET", path: "/", body: Data())
        let nonce = header.split(separator: " ")[1].split(separator: ".")[1]
        XCTAssertEqual(nonce.count, 32)
        XCTAssertTrue(nonce.allSatisfy { $0.isHexDigit && !$0.isUppercase })
    }

    func testRandomSecretRoundTripsThroughHex() {
        let hex = Signer.randomSecretHex()
        XCTAssertEqual(hex.count, 64)
        XCTAssertEqual(Signer.decodeHex(hex).count, 32)
    }
}
