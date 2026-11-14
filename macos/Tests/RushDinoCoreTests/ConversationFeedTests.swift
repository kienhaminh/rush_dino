import Foundation
import XCTest
import RushDinoCore

@MainActor
final class ConversationFeedTests: XCTestCase {
    func testSnapshotHistoryThenDeltaPreservesTextOrderIdentityAndRemovals() async throws {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        var reads = 0
        fixture.handler = { request in
            XCTAssertNotNil(request.request.value(forHTTPHeaderField: "Authorization"))
            switch request.request.url!.path {
            case "/api/conversations/desktop/messages":
                XCTAssertEqual(request.request.url!.query, "before=history-token")
                request.respond(200, #"{"messages":[\#(Self.message("old", "1999", 0, "1"))],"olderCursor":null}"#)
            default:
                reads += 1
                if reads == 1 {
                    XCTAssertNil(request.request.url!.query)
                    request.respond(200, Self.snapshot([
                        Self.message("ten", "2026-01-01T00:00:00Z", 0, "10"),
                        Self.message("nine", "2026-01-01T00:00:00Z", 0, "9"),
                        Self.message("huge-high", "2026-01-01T00:00:00Z", 0, "9007199254740993"),
                        Self.message("huge-low", "2026-01-01T00:00:00Z", 0, "9007199254740992"),
                        Self.message("negative", "2026-01-01T00:00:00Z", 0, "-10"),
                        Self.message("negative-next", "2026-01-01T00:00:00Z", 0, "-2"),
                        Self.message("text-first", "2026-01-01 23:59:59", 1, "11"),
                        Self.message("tool", "2026-01-01T00:00:00Z", 1, "1"),
                    ], older: "history-token"))
                } else {
                    XCTAssertEqual(request.request.url!.query, "cursor=live-token")
                    request.respond(200, Self.delta(upserts: [Self.message("nine", "2026-01-01T00:00:00Z", 0, "9", content: "updated")], removed: ["old"]))
                }
            }
        }
        let feed = ConversationFeed(api: fixture.api, conversationID: "desktop")
        defer { feed.stop() }
        await feed.refresh()
        XCTAssertNil(feed.error)
        XCTAssertEqual(feed.messages.map(\.id), ["text-first", "negative", "negative-next", "nine", "ten", "huge-low", "huge-high", "tool"])
        XCTAssertEqual(feed.messages.first { $0.id == "nine" }?.content, "updated")
        XCTAssertEqual(feed.cursor, "delta-token")
    }

    func testSSEReconnectReadsDurableCursorAndDoesNotPollWhileConnected() async throws {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        var connections = 0
        var reads = 0
        var authorizations: [String] = []
        let cancelled = expectation(description: "active SSE cancelled")
        fixture.handler = { request in
            XCTAssertEqual(request.request.httpMethod, "GET")
            if request.request.url!.path.hasSuffix("/events") {
                connections += 1
                XCTAssertNil(request.request.value(forHTTPHeaderField: "Last-Event-ID"))
                authorizations.append(request.request.value(forHTTPHeaderField: "Authorization") ?? "")
                if connections == 2 { request.onStop = { cancelled.fulfill() } }
                request.events([
                    ": keepalive\r", "\nevent: irrelevant\rdata: {}\r\r",
                    "id: never-a-cursor\nevent: changed\r", "\ndata: {}\r\n\r", "\n",
                ], finish: connections == 1)
            } else {
                reads += 1
                if request.request.url!.query == nil {
                    request.respond(200, Self.snapshot([Self.message("initial", "a", 0, "1")]))
                } else {
                    let expected = reads == 2 ? "cursor=live-token" : "cursor=delta-token"
                    XCTAssertEqual(request.request.url!.query, expected)
                    request.respond(200, Self.delta(upserts: connections >= 2 ? [Self.message("gap", "z", 0, "2")] : []))
                }
            }
        }
        let feed = ConversationFeed(api: fixture.api, conversationID: "desktop")
        defer { feed.stop() }
        await feed.refresh()
        feed.start()
        let deadline = Date().addingTimeInterval(4)
        while !feed.messages.contains(where: { $0.id == "gap" }), Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(feed.connected)
        XCTAssertEqual(feed.messages.map(\.id), ["initial", "gap"])
        XCTAssertEqual(connections, 2)
        XCTAssertEqual(Set(authorizations).count, 2, "Reconnect must sign a fresh request")
        let before = reads
        try await Task.sleep(for: .milliseconds(3200))
        XCTAssertEqual(reads, before, "Connected SSE must not be backed by delta polling")
        feed.stop()
        await fulfillment(of: [cancelled], timeout: 2)
        XCTAssertFalse(feed.connected)
    }

    func testExpiredDeltaReplacesRatherThanMergesSnapshot() async throws {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        var reads = 0
        fixture.handler = { request in
            reads += 1
            switch reads {
            case 1: request.respond(200, Self.snapshot([Self.message("before-reset", "now", 0, "1")]))
            case 2: request.respond(200, Self.delta())
            case 3:
                XCTAssertEqual(request.request.url!.query, "cursor=delta-token")
                request.respond(409, #"{"error":"conversation_resync_required: read a snapshot"}"#)
            case 4:
                XCTAssertNil(request.request.url!.query)
                request.respond(200, Self.snapshot([Self.message("after-reset", "now", 0, "2")]))
            default: request.respond(200, Self.delta())
            }
        }
        let feed = ConversationFeed(api: fixture.api, conversationID: "desktop")
        defer { feed.stop() }
        await feed.refresh()
        await feed.refresh()
        XCTAssertNil(feed.error)
        XCTAssertEqual(feed.messages.map(\.id), ["after-reset"])
    }

    func testExpiredHistoryDiscardsTheOldPagingCutAndRestartsWithASnapshot() async {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        var snapshots = 0
        fixture.handler = { request in
            if request.request.url!.path.hasSuffix("/messages") {
                XCTAssertEqual(request.request.url!.query, "before=expired-history")
                request.respond(409, #"{"error":"conversation_resync_required: history expired"}"#)
            } else if request.request.url!.query == nil {
                snapshots += 1
                request.respond(200, snapshots == 1
                    ? Self.snapshot([Self.message("stale", "a", 0, "1")], older: "expired-history")
                    : Self.snapshot([Self.message("fresh", "z", 0, "2")]))
            } else {
                XCTAssertEqual(request.request.url!.query, "cursor=live-token")
                request.respond(200, Self.delta())
            }
        }
        let feed = ConversationFeed(api: fixture.api, conversationID: "desktop")
        defer { feed.stop() }
        await feed.refresh()
        XCTAssertNotNil(feed.error)
        XCTAssertNil(feed.cursor, "A history token must never advance the live cursor")
        await feed.refresh()
        XCTAssertEqual(snapshots, 2)
        XCTAssertNil(feed.error)
        XCTAssertEqual(feed.messages.map(\.id), ["fresh"])
    }

    func testTerminalFailuresReportObservedOrAdmittedRunsOnceNotHistoricalFailures() async throws {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        var response = Self.snapshot([]).replacingOccurrences(of: "\"activeRun\":null", with: #""activeRun":{"id":"live","state":"running"}"#)
        fixture.handler = { request in
            if request.request.url?.path == "/api/runs/late-admission" {
                request.respond(200, #"{"snapshot":{"id":"late-admission","state":"failed","error":"Failure beat admission response"},"events":[]}"#)
            } else {
                request.respond(200, request.request.url?.query != nil && response.contains("\"kind\":\"snapshot\"") ? Self.delta() : response)
            }
        }
        let feed = ConversationFeed(api: fixture.api, conversationID: "desktop")
        defer { feed.stop() }
        var failures: [String] = []
        feed.onRunFailure = { run in failures.append("\(run.id): \(run.error ?? "missing")") }
        await feed.refresh()
        response = Self.delta().replacingOccurrences(of: "\"runUpserts\":[]", with: #""runUpserts":[{"id":"old","state":"failed","error":"old provider failure"},{"id":"live","state":"failed","error":"Provider rejected the request"}]"#)
            .replacingOccurrences(of: "\"removedRunIds\":[]", with: #""removedRunIds":[],"state":{"activeRun":null,"pendingInputRequests":[],"latestMetrics":null,"epochId":"epoch"}"#)
        await feed.refresh()
        XCTAssertNil(feed.state?.activeRun)
        XCTAssertEqual(failures, ["live: Provider rejected the request"])
        await feed.refresh()
        XCTAssertEqual(failures.count, 1, "Repeated deltas or historical updates must not re-open a dismissed error")

        // Admission can finish before SSE ever observes an active run.
        let fast = try JSONDecoder().decode(ConversationRun.self, from: Data(#"{"id":"fast","state":"failed","error":"Tool failed before the first hint"}"#.utf8))
        feed.observeAdmission(fast)
        XCTAssertEqual(failures, ["live: Provider rejected the request", "fast: Tool failed before the first hint"])
        await feed.refresh()
        XCTAssertEqual(failures.count, 2)

        // A terminal delta (or a 409 replacement) can beat the POST response.
        let late = try JSONDecoder().decode(ConversationRun.self, from: Data(#"{"id":"late-admission","state":"running"}"#.utf8))
        feed.observeAdmission(late)
        await feed.refresh()
        XCTAssertEqual(failures.last, "late-admission: Failure beat admission response")
        await feed.refresh()
        XCTAssertEqual(failures.count, 3)
    }

    func testNotificationDuringReadIsNotLostAndStopRejectsLateResponse() async throws {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        fixture.handler = { request in
            request.respond(200, request.request.url?.query == nil ? Self.snapshot([Self.message("initial", "a", 0, "1")]) : Self.delta())
        }
        let feed = ConversationFeed(api: fixture.api, conversationID: "desktop")
        await feed.refresh()
        let started = expectation(description: "delta in flight")
        let queued = expectation(description: "second hint arrived")
        var held: ConversationURLProtocol?
        fixture.handler = { request in held = request; started.fulfill() }
        let first = Task { await feed.refresh() }
        await fulfillment(of: [started], timeout: 2)
        let second = Task { queued.fulfill(); await feed.refresh() }
        await fulfillment(of: [queued], timeout: 2)
        fixture.handler = { request in request.respond(200, Self.delta(upserts: [Self.message("new", "z", 0, "2")])) }
        held?.respond(200, Self.delta())
        await first.value
        await second.value
        XCTAssertEqual(feed.messages.map(\.id), ["initial", "new"])

        let later = expectation(description: "delta in flight")
        fixture.handler = { _ in later.fulfill() }
        let late = Task { await feed.refresh() }
        await fulfillment(of: [later], timeout: 2)
        feed.stop()
        await late.value
        XCTAssertEqual(feed.messages.map(\.id), ["initial", "new"])
    }

    func testAdmissionSteeringAndApprovalUseHTTPWithoutMutationRetry() async throws {
        let fixture = ConversationHTTPFixture()
        defer { fixture.close() }
        var paths: [String] = []
        fixture.handler = { request in
            paths.append(request.request.url!.path)
            XCTAssertEqual(request.request.httpMethod, "POST")
            let body = JSONValue.parse(request.body)
            switch paths.count {
            case 1:
                XCTAssertEqual(body["conversationId"]?.stringValue, "desktop")
                XCTAssertEqual(body["message"]?.stringValue, "hello")
                XCTAssertEqual(body["skillNames"], .array([]))
                request.respond(200, #"{"id":"run/1","state":"running"}"#)
            case 2:
                XCTAssertEqual(body["requestId"]?.stringValue, "steering-id")
                XCTAssertNil(body["conversationId"])
                request.respond(200, #"{"id":"run/1","state":"running"}"#)
            case 3:
                XCTAssertEqual(body["displayedCommand"]?.stringValue, "pwd")
                XCTAssertEqual(body["values"]?["approved"]?.boolValue, true)
                request.respond(200, "{}")
            case 4:
                XCTAssertEqual(body["status"]?.stringValue, "cancelled")
                XCTAssertNil(body["values"])
                XCTAssertNil(body["displayedCommand"])
                request.respond(200, "{}")
            default: request.respond(503, "{}")
            }
        }
        _ = try await fixture.api.submitChat("hello", conversationID: "desktop")
        _ = try await fixture.api.submitChat("instead", conversationID: "desktop", steering: .init(runID: "run/1", requestID: "steering-id"))
        try await fixture.api.answerChatInput("q/1", values: ["approved": .bool(true)], displayedCommand: "pwd")
        try await fixture.api.answerChatInput("q/1", values: nil, displayedCommand: "pwd")
        do {
            _ = try await fixture.api.submitChat("uncertain", conversationID: "desktop")
            XCTFail("expected admission failure")
        } catch { XCTAssertEqual((error as? APIError)?.statusCode, 503) }
        XCTAssertEqual(paths, ["/api/runs", "/api/runs/run/1/steer", "/api/input-requests/q/1", "/api/input-requests/q/1", "/api/runs"])
    }

    static func message(_ id: String, _ timestamp: String, _ stream: Int, _ position: String, content: String = "stored") -> String {
        #"{"message":{"id":"\#(id)","role":"assistant","content":"\#(content)","created_at":"\#(timestamp)"},"order":{"createdAtText":"\#(timestamp)","stream":\#(stream),"position":"\#(position)"}}"#
    }

    static func snapshot(_ messages: [String], older: String? = nil) -> String {
        #"{"kind":"snapshot","cursor":"live-token","messages":[\#(messages.joined(separator: ","))],"olderCursor":\#(older.map { "\"\($0)\"" } ?? "null"),"state":{"activeRun":null,"pendingInputRequests":[],"latestMetrics":null,"epochId":"epoch"}}"#
    }

    static func delta(upserts: [String] = [], removed: [String] = []) -> String {
        #"{"kind":"delta","cursor":"delta-token","upserts":[\#(upserts.joined(separator: ","))],"removedMessageIds":\#(String(data: try! JSONEncoder().encode(removed), encoding: .utf8)!),"runUpserts":[],"removedRunIds":[]}"#
    }
}

@MainActor
private final class ConversationHTTPFixture {
    let api: APIClient
    let session: URLSession
    let host = "conversation-\(UUID().uuidString).example"
    var handler: ((ConversationURLProtocol) -> Void)?

    init() {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ConversationURLProtocol.self]
        session = URLSession(configuration: configuration)
        api = APIClient(baseURL: "http://\(host)", secretHex: String(repeating: "0", count: 64), session: session)
        ConversationURLProtocol.register(host) { [weak self] request in
            Task { @MainActor in self?.handler?(request) }
        }
    }

    func close() {
        session.invalidateAndCancel()
        ConversationURLProtocol.unregister(host)
    }
}

private final class ConversationURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    private static var handlers: [String: @Sendable (ConversationURLProtocol) -> Void] = [:]
    var onStop: (() -> Void)?
    static func register(_ host: String, handler: @escaping @Sendable (ConversationURLProtocol) -> Void) {
        lock.lock(); defer { lock.unlock() }; handlers[host.lowercased()] = handler
    }
    static func unregister(_ host: String) { lock.lock(); defer { lock.unlock() }; handlers[host.lowercased()] = nil }
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        Self.lock.lock()
        let handler = request.url?.host.flatMap { Self.handlers[$0.lowercased()] }
        Self.lock.unlock()
        handler?(self)
    }
    var body: Data {
        if let data = request.httpBody { return data }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open(); defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count <= 0 { break }
            data.append(contentsOf: buffer.prefix(count))
        }
        return data
    }
    func respond(_ status: Int, _ body: String) {
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil,
                                                           headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    func events(_ chunks: [String], finish: Bool) {
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil,
                                                           headerFields: ["Content-Type": "text/event-stream; charset=utf-8"])!, cacheStoragePolicy: .notAllowed)
        for chunk in chunks { client?.urlProtocol(self, didLoad: Data(chunk.utf8)) }
        if finish { client?.urlProtocolDidFinishLoading(self) }
    }
    override func stopLoading() { onStop?() }
}
