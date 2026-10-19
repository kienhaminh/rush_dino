import Foundation
import XCTest
@testable import RushDinoCore

/// "Dream now" follows the dream it started, or the one already running, until it ends.
final class DreamAPITests: XCTestCase {
    func testStartingADreamReturnsTheRunToFollow() async throws {
        let api = Self.client { request in
            XCTAssertEqual(request.httpMethod, "POST")
            return Self.response(202, #"{"run":{"id":"dream-1","status":"running"}}"#)
        }

        let id = try await api.startDream()

        XCTAssertEqual(id, "dream-1")
    }

    func testStartingWhileADreamRunsFollowsTheRunningOne() async throws {
        let api = Self.client { request in
            if request.httpMethod == "POST" {
                return Self.response(409, #"{"error":{"message":"a global dream is already running"}}"#)
            }
            XCTAssertEqual(request.url?.path, "/api/dreams")
            return Self.response(200, #"{"runs":[{"id":"dream-0","status":"running"}]}"#)
        }

        let id = try await api.startDream()

        XCTAssertEqual(id, "dream-0")
    }

    func testAFinishedDreamIsNoLongerRunning() async throws {
        let api = Self.client { request in
            XCTAssertEqual(request.url?.path, "/api/dreams/dream-1")
            return Self.response(200, #"{"id":"dream-1","status":"completed"}"#)
        }

        let running = try await api.isDreamRunning("dream-1")

        XCTAssertFalse(running)
    }

    private static func client(handler: @escaping DreamURLProtocol.Handler) -> APIClient {
        let host = "dreams-\(UUID().uuidString.lowercased()).example"
        DreamURLProtocol.register(handler, for: host)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [DreamURLProtocol.self]
        return APIClient(
            baseURL: "http://\(host)",
            secretHex: String(repeating: "0", count: 64),
            session: URLSession(configuration: configuration)
        )
    }

    private static func response(_ status: Int, _ body: String) -> (HTTPURLResponse, Data) {
        (
            HTTPURLResponse(
                url: URL(string: "http://localhost")!,
                statusCode: status,
                httpVersion: nil,
                headerFields: ["Content-Type": "application/json"]
            )!,
            Data(body.utf8)
        )
    }
}

/// Answers every request to a registered host with its handler.
private final class DreamURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest) -> (HTTPURLResponse, Data)
    private static let lock = NSLock()
    private static var handlers: [String: Handler] = [:]

    static func register(_ handler: @escaping Handler, for host: String) {
        lock.lock()
        handlers[host] = handler
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let handler = request.url?.host.flatMap { Self.handlers[$0] }
        Self.lock.unlock()
        guard let handler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        let (response, data) = handler(request)
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
