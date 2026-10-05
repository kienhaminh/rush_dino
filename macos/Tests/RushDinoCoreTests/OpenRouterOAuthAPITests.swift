import Foundation
import XCTest
@testable import RushDinoCore

final class OpenRouterOAuthAPITests: XCTestCase {
    private let callbackURL = URL(string: "http://localhost:51342/openrouter/callback")!
    private let state = "4D2B7F09-6A31-45AB-B369-2641028C8E1D"

    func testStartSendsBoundCallbackAndStateAndValidatesAuthURL() async throws {
        let callbackURL = self.callbackURL
        let state = self.state
        let authURL = Self.authURL(callbackURL: callbackURL, state: state)
        let session = Self.client { request in
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(request.url?.path, "/api/providers/openrouter/connect/start")
            let body = try Self.requestBody(request)
            let value = JSONValue.parse(body)
            XCTAssertEqual(value["callback_url"]?.stringValue, callbackURL.absoluteString)
            XCTAssertEqual(value["state"]?.stringValue, state)
            return Self.response(
                #"{"profile_id":"profile-1","session_id":"session-1","auth_url":"\#(authURL)"}"#
            )
        }

        let result = try await session.startOpenRouterOAuth(callbackURL: callbackURL, state: state)

        XCTAssertEqual(result.profileID, "profile-1")
        XCTAssertEqual(result.sessionID, "session-1")
        XCTAssertEqual(result.authURL.absoluteString, authURL)
    }

    func testStartRejectsForgedAuthURLsAndMismatchedOrDuplicateParameters() async {
        let forgedURLs = [
            "https://evil.example/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)\(Self.challengeQuery)",
            "https://openrouter.ai.evil.example/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)\(Self.challengeQuery)",
            "https://user@openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)\(Self.challengeQuery)",
            "https://openrouter.ai:444/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)\(Self.challengeQuery)",
            "https://openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)\(Self.challengeQuery)#fragment",
            "https://openrouter.ai/auth?callback_url=http%3A%2F%2Flocalhost%3A1%2Fwrong&state=\(state)\(Self.challengeQuery)",
            "https://openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&state=wrong\(Self.challengeQuery)",
            "https://openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&callback_url=\(callbackURL.absoluteString)&state=\(state)\(Self.challengeQuery)",
            "https://openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)&state=\(state)\(Self.challengeQuery)",
            "https://openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)&code_challenge_method=plain&code_challenge=\(Self.challenge)",
            "https://openrouter.ai/auth?callback_url=\(callbackURL.absoluteString)&state=\(state)&code_challenge_method=S256&code_challenge=short",
        ]

        for authURL in forgedURLs {
            let api = Self.client { _ in
                Self.response(
                    #"{"profile_id":"profile-1","session_id":"session-1","auth_url":"\#(authURL)"}"#
                )
            }
            do {
                _ = try await api.startOpenRouterOAuth(callbackURL: callbackURL, state: state)
                XCTFail("Expected auth URL to be rejected: \(authURL)")
            } catch let error as APIError {
                XCTAssertTrue(error.message.contains("unsupported"))
            } catch {
                XCTFail("Unexpected error for \(authURL): \(error)")
            }
        }
    }

    func testCompleteAndCancelUseSessionIDAndRedirectURL() async throws {
        let session = OpenRouterOAuthSession(
            profileID: "profile-1",
            sessionID: "session-1",
            authURL: URL(string: Self.authURL(callbackURL: callbackURL, state: state))!,
            callbackURL: callbackURL,
            state: state
        )
        let redirectURL = "http://localhost:51342/openrouter/callback?code=secret&state=\(state)"
        let completeClient = Self.client { request in
            XCTAssertEqual(request.url?.path, "/api/providers/openrouter/connect/complete")
            let body = JSONValue.parse(try Self.requestBody(request))
            XCTAssertEqual(body["session_id"]?.stringValue, "session-1")
            XCTAssertEqual(body["redirect_url"]?.stringValue, redirectURL)
            return Self.response(#"{"status":"connected","profile_id":"profile-1"}"#)
        }

        let profileID = try await completeClient.completeOpenRouterOAuth(session, redirectURL: redirectURL)
        XCTAssertEqual(profileID, "profile-1")

        let cancelClient = Self.client { request in
            XCTAssertEqual(request.url?.path, "/api/providers/openrouter/connect/cancel")
            let body = JSONValue.parse(try Self.requestBody(request))
            XCTAssertEqual(body["session_id"]?.stringValue, "session-1")
            return Self.response(#"{"status":"cancelled"}"#)
        }
        try await cancelClient.cancelOpenRouterOAuth(sessionID: "session-1")
    }

    func testCompleteRejectsWrongProfileOrUnconnectedResponse() async {
        let session = OpenRouterOAuthSession(
            profileID: "profile-1",
            sessionID: "session-1",
            authURL: URL(string: Self.authURL(callbackURL: callbackURL, state: state))!,
            callbackURL: callbackURL,
            state: state
        )
        for response in [
            #"{"status":"connected","profile_id":"profile-2"}"#,
            #"{"status":"pending","profile_id":"profile-1"}"#,
        ] {
            do {
                _ = try await Self.client { _ in Self.response(response) }
                    .completeOpenRouterOAuth(session, redirectURL: "http://localhost:51342/openrouter/callback?code=x&state=\(state)")
                XCTFail("Expected completion response to be rejected: \(response)")
            } catch let error as APIError {
                XCTAssertTrue(error.message.contains("did not complete"))
            } catch {
                XCTFail("Unexpected error: \(error)")
            }
        }
    }

    func testCompleteRejectsRedirectOutsideItsBoundCallback() async {
        let session = OpenRouterOAuthSession(
            profileID: "profile-1",
            sessionID: "session-1",
            authURL: URL(string: Self.authURL(callbackURL: callbackURL, state: state))!,
            callbackURL: callbackURL,
            state: state
        )
        let invalidRedirects = [
            "http://localhost:51343/openrouter/callback?code=x&state=\(state)",
            "http://127.0.0.1:51342/openrouter/callback?code=x&state=\(state)",
            "http://localhost:51342/openrouter/callback?code=x&state=wrong",
            "http://localhost:51342/openrouter/callback?code=x&state=\(state)&state=\(state)",
            "http://localhost:51342/openrouter/callback?code=x&code=y&state=\(state)",
            "http://localhost:51342/openrouter/callback?state=\(state)",
        ]
        for redirect in invalidRedirects {
            do {
                _ = try await Self.client { _ in
                    XCTFail("Invalid callback reached the server")
                    return Self.response(#"{"status":"connected","profile_id":"profile-1"}"#)
                }.completeOpenRouterOAuth(session, redirectURL: redirect)
                XCTFail("Expected callback to be rejected: \(redirect)")
            } catch let error as APIError {
                XCTAssertTrue(error.message.contains("callback is invalid"))
            } catch {
                XCTFail("Unexpected error: \(error)")
            }
        }
    }

    func testLoopbackReceiverRoundTripsMatchingOpenRouterState() async throws {
        let state = UUID().uuidString
        let receiver = try await ProviderOAuthCallback.start(
            redirectURL: URL(string: "http://localhost:0/openrouter/callback")!,
            state: state,
            timeout: 10
        )
        defer { receiver.cancel() }
        let received = Task { try await receiver.waitForCallback() }

        var invalidComponents = URLComponents(url: receiver.redirectURL, resolvingAgainstBaseURL: false)!
        invalidComponents.queryItems = [
            URLQueryItem(name: "code", value: "ignored"),
            URLQueryItem(name: "state", value: "wrong-state"),
        ]
        let (_, invalidResponse) = try await URLSession.shared.data(from: invalidComponents.url!)
        XCTAssertEqual((invalidResponse as? HTTPURLResponse)?.statusCode, 400)

        invalidComponents.queryItems = [
            URLQueryItem(name: "code", value: "ignored"),
            URLQueryItem(name: "state", value: state),
            URLQueryItem(name: "state", value: state),
        ]
        let (_, duplicateResponse) = try await URLSession.shared.data(from: invalidComponents.url!)
        XCTAssertEqual((duplicateResponse as? HTTPURLResponse)?.statusCode, 400)

        var callbackComponents = URLComponents(url: receiver.redirectURL, resolvingAgainstBaseURL: false)!
        callbackComponents.queryItems = [
            URLQueryItem(name: "code", value: "fixture-code/+%2F"),
            URLQueryItem(name: "state", value: state),
        ]
        let (body, response) = try await URLSession.shared.data(from: callbackComponents.url!)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        XCTAssertTrue(String(data: body, encoding: .utf8)?.contains("received") == true)

        let callback = try await received.value
        let query = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems
        XCTAssertEqual(query?.first(where: { $0.name == "code" })?.value, "fixture-code/+%2F")
        XCTAssertEqual(query?.first(where: { $0.name == "state" })?.value, state)
    }

    private static let challenge = String(repeating: "A", count: 43)
    private static var challengeQuery: String {
        "&code_challenge_method=S256&code_challenge=\(challenge)"
    }

    private static func client(handler: @escaping OAuthURLProtocol.Handler) -> APIClient {
        let host = "oauth-\(UUID().uuidString.lowercased()).example"
        OAuthURLProtocol.register(handler, for: host)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [OAuthURLProtocol.self]
        return APIClient(
            baseURL: "http://\(host)",
            secretHex: String(repeating: "0", count: 64),
            session: URLSession(configuration: configuration)
        )
    }

    private static func response(_ body: String) -> (HTTPURLResponse, Data) {
        (
            HTTPURLResponse(
                url: URL(string: "http://localhost")!,
                statusCode: 200,
                httpVersion: nil,
                headerFields: ["Content-Type": "application/json"]
            )!,
            Data(body.utf8)
        )
    }

    private static func requestBody(_ request: URLRequest) throws -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else {
            throw APIError(message: "The request body was not provided.")
        }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = buffer.withUnsafeMutableBufferPointer { buffer in
                stream.read(buffer.baseAddress!, maxLength: buffer.count)
            }
            if count == 0 { return data }
            if count < 0 { throw stream.streamError ?? URLError(.cannotDecodeContentData) }
            data.append(contentsOf: buffer.prefix(count))
        }
    }

    private static func authURL(callbackURL: URL, state: String) -> String {
        var components = URLComponents(string: "https://openrouter.ai/auth")!
        components.queryItems = [
            URLQueryItem(name: "callback_url", value: callbackURL.absoluteString),
            URLQueryItem(name: "state", value: state),
            URLQueryItem(name: "code_challenge_method", value: "S256"),
            URLQueryItem(name: "code_challenge", value: challenge),
        ]
        return components.string!
    }
}

private final class OAuthURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = (URLRequest) throws -> (HTTPURLResponse, Data)
    private static let lock = NSLock()
    private static var handlers: [String: Handler] = [:]

    static func register(_ handler: @escaping Handler, for host: String) {
        Self.lock.lock()
        Self.handlers[host] = handler
        Self.lock.unlock()
    }

    override init(request: URLRequest, cachedResponse: CachedURLResponse?, client: URLProtocolClient?) {
        super.init(request: request, cachedResponse: cachedResponse, client: client)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let handler = request.url?.host.flatMap { Self.handlers.removeValue(forKey: $0) }
        Self.lock.unlock()
        guard let handler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        do {
            let (response, data) = try handler(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}
