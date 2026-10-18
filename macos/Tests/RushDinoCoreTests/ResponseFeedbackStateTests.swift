import Foundation
import XCTest
@testable import RushDinoCore

/// Failure modes: a reply displayed again is reported again; a failed report is never retried;
/// a rating the server refused stays shown; a saved rating is undone; the app posts to the
/// wrong path or sends the wrong body.
@MainActor
final class ResponseFeedbackStateTests: XCTestCase {
    private struct Refused: Error {}

    func testAReplyIsReportedSeenOncePerLaunch() async {
        let state = ResponseFeedbackState()
        var sent = 0
        await state.reportSeen("a1") { sent += 1 }
        await state.reportSeen("a1") { sent += 1 }
        await state.reportSeen("a2") { sent += 1 }
        XCTAssertEqual(sent, 2)
    }

    func testAFailedSeenReportIsRetriedOnTheNextDisplay() async {
        let state = ResponseFeedbackState()
        var attempts = 0
        await state.reportSeen("a1") {
            attempts += 1
            throw Refused()
        }
        await state.reportSeen("a1") { attempts += 1 }
        await state.reportSeen("a1") { attempts += 1 }
        XCTAssertEqual(attempts, 2)
    }

    func testARefusedRatingRollsBackToThePreviousOne() async throws {
        let state = ResponseFeedbackState()
        try await state.rate("a1", .up) {}
        do {
            try await state.rate("a1", .down) { throw Refused() }
            XCTFail("the refusal was swallowed")
        } catch is Refused {}
        XCTAssertEqual(state.ratings["a1"], .up)
        do {
            try await state.rate("a2", .down) { throw Refused() }
        } catch is Refused {}
        XCTAssertNil(state.ratings["a2"])
    }

    func testARatingShowsWhileItIsBeingSaved() async throws {
        let state = ResponseFeedbackState()
        var shown: ResponseRating?
        try await state.rate("a1", .down) { shown = state.ratings["a1"] }
        XCTAssertEqual(shown, .down)
        XCTAssertEqual(state.ratings["a1"], .down)
    }

    func testSeenAndFeedbackPostToTheReplysPaths() async throws {
        let recorder = FeedbackRecorder()
        let api = recorder.client()
        try await api.markResponseSeen(conversationID: "desktop", messageID: "a1")
        try await api.sendResponseFeedback(
            conversationID: "desktop", messageID: "a1",
            feedback: try XCTUnwrap(ResponseFeedback(rating: .down, correction: "Use tabs."))
        )
        let requests = recorder.requests
        XCTAssertEqual(requests.map(\.method), ["POST", "POST"])
        XCTAssertEqual(requests.map(\.path), [
            "/api/conversations/desktop/messages/a1/seen",
            "/api/conversations/desktop/messages/a1/feedback",
        ])
        let body = (try? JSONSerialization.jsonObject(with: requests[1].body)) as? [String: String]
        XCTAssertEqual(body, ["rating": "down", "correction": "Use tabs."])
    }
}

/// Answers every request to its host with `{}` and records it.
private final class FeedbackRecorder: @unchecked Sendable {
    struct Request {
        let method: String
        let path: String
        let body: Data
    }

    private let host = "feedback-\(UUID().uuidString.lowercased()).example"
    private let lock = NSLock()
    private var recorded: [Request] = []

    var requests: [Request] {
        lock.lock()
        defer { lock.unlock() }
        return recorded
    }

    func client() -> APIClient {
        RecordingURLProtocol.register(self, for: host)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RecordingURLProtocol.self]
        return APIClient(
            baseURL: "http://\(host)",
            secretHex: String(repeating: "0", count: 64),
            session: URLSession(configuration: configuration)
        )
    }

    fileprivate func record(_ request: URLRequest) {
        let body = request.httpBody ?? request.httpBodyStream.map(Self.read) ?? Data()
        lock.lock()
        recorded.append(Request(method: request.httpMethod ?? "", path: request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false)?.percentEncodedPath } ?? "", body: body))
        lock.unlock()
    }

    private static func read(_ stream: InputStream) -> Data {
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = buffer.withUnsafeMutableBufferPointer { stream.read($0.baseAddress!, maxLength: $0.count) }
            if count <= 0 { return data }
            data.append(contentsOf: buffer.prefix(count))
        }
    }
}

private final class RecordingURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    private static var recorders: [String: FeedbackRecorder] = [:]

    static func register(_ recorder: FeedbackRecorder, for host: String) {
        lock.lock()
        recorders[host] = recorder
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let recorder = request.url?.host.flatMap { Self.recorders[$0] }
        Self.lock.unlock()
        guard let recorder, let url = request.url else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        recorder.record(request)
        let response = HTTPURLResponse(
            url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data("{}".utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
