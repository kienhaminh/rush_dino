import CryptoKit
import Foundation

/// HMAC-SHA256 request signer, mirroring the server's auth scheme.
///
/// Canonical string: `{timestamp}:{nonce}:{METHOD}:{path}:{sha256_hex(body)}`.
/// The server verifies against the URI path only, so any query is dropped.
/// Header value: `HMAC-SHA256 {timestamp}.{nonce}.{base64url_nopad(signature)}`.
public enum Signer {
    public static func authorization(
        secret: Data,
        method: String,
        path: String,
        body: Data,
        timestamp: UInt64 = UInt64(Date().timeIntervalSince1970),
        nonce: String = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
    ) -> String {
        let bodyHash = SHA256.hash(data: body).map { String(format: "%02x", $0) }.joined()
        let path = path.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? path
        let canonical = "\(timestamp):\(nonce):\(method):\(path):\(bodyHash)"
        let mac = HMAC<SHA256>.authenticationCode(
            for: Data(canonical.utf8),
            using: SymmetricKey(data: secret)
        )
        return "HMAC-SHA256 \(timestamp).\(nonce).\(base64URLNoPad(Data(mac)))"
    }

    /// Decode a lowercase/uppercase hex string; invalid pairs are skipped.
    public static func decodeHex(_ hex: String) -> Data {
        let chars = Array(hex.utf8)
        var bytes = [UInt8]()
        bytes.reserveCapacity(chars.count / 2)
        var index = 0
        while index + 1 < chars.count {
            if let byte = UInt8(String(decoding: chars[index...index + 1], as: UTF8.self), radix: 16) {
                bytes.append(byte)
            }
            index += 2
        }
        return Data(bytes)
    }

    public static func randomSecretHex() -> String {
        var generator = SystemRandomNumberGenerator()
        return (0..<32).map { _ in String(format: "%02x", UInt8.random(in: 0...255, using: &generator)) }
            .joined()
    }

    static func base64URLNoPad(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}
