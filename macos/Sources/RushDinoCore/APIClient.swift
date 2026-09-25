import Foundation

public struct APIError: LocalizedError, Sendable {
    public let message: String
    public var errorDescription: String? { message }

    public init(message: String) {
        self.message = message
    }
}

/// HTTP client for the RushDino server with HMAC-signed requests.
public final class APIClient: Sendable {
    public let baseURL: String
    private let secret: Data
    private let session: URLSession

    public init(baseURL: String, secretHex: String, session: URLSession = .shared) {
        self.baseURL = baseURL
        self.secret = Signer.decodeHex(secretHex)
        self.session = session
    }

    /// Signed `Authorization` header value for a bodyless GET (e.g. the WebSocket upgrade).
    public func authorization(method: String = "GET", path: String, body: Data = Data()) -> String {
        Signer.authorization(secret: secret, method: method, path: path, body: body)
    }

    public func getJSON(_ path: String) async throws -> JSONValue {
        JSONValue.parse(try await request("GET", path, body: nil))
    }

    @discardableResult
    public func postJSON(_ path: String, body: JSONValue?) async throws -> JSONValue {
        let data = try body.map { try JSONEncoder().encode($0) }
        return JSONValue.parse(try await request("POST", path, body: data))
    }

    public func get<T: Decodable>(_ path: String, as type: T.Type = T.self) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await request("GET", path, body: nil))
    }

    private func request(_ method: String, _ path: String, body: Data?) async throws -> Data {
        guard let url = URL(string: baseURL + path) else {
            throw APIError(message: "Invalid URL \(baseURL)\(path)")
        }
        var request = URLRequest(url: url, timeoutInterval: 30)
        request.httpMethod = method
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        // Sign over the exact path + query and the exact body bytes sent.
        request.setValue(
            authorization(method: method, path: path, body: body ?? Data()),
            forHTTPHeaderField: "Authorization"
        )
        let (data, response) = try await session.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw APIError(message: "Server returned \(status): \(String(decoding: data, as: UTF8.self))")
        }
        return data
    }
}
