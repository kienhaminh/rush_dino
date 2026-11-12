import Foundation
import XCTest
import RushDinoCore
@testable import RushDinoMac

@MainActor
final class PromptEpochTests: XCTestCase {
    func testApplyFinishingAfterAnotherConversationLoadsDoesNotPublish() async throws {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        let apply = Task { await store.applyPendingPromptChanges() }
        await fulfillment(of: [fixture.applyStarted], timeout: 2)

        await fixture.select("B")
        XCTAssertNil(store.conversationEpochId)
        XCTAssertNil(store.pendingPromptChanges)
        XCTAssertFalse(store.promptRefreshPending)
        await store.reloadHistory()
        XCTAssertEqual(store.conversationEpochId, "epoch-B")
        let history = store.messages

        fixture.finishApply()
        await apply.value

        XCTAssertEqual(store.conversationEpochId, "epoch-B")
        XCTAssertEqual(store.pendingPromptChanges, true)
        XCTAssertEqual(store.messages, history)
        XCTAssertNil(store.error)
    }

    func testStaleApplyErrorDoesNotReplaceSelectedConversationsError() async {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        let apply = Task { await store.applyPendingPromptChanges() }
        await fulfillment(of: [fixture.applyStarted], timeout: 2)
        await fixture.select("B")
        await store.reloadHistory()
        store.error = "B's current error"

        fixture.finishApply(status: 500)
        await apply.value

        XCTAssertEqual(store.error, "B's current error")
        XCTAssertEqual(store.conversationEpochId, "epoch-B")
        XCTAssertEqual(store.pendingPromptChanges, true)
        XCTAssertFalse(store.promptRefreshPending)
    }

    func testEarlierApplyCannotPublishOrClearNewApplyAfterSwitchingAwayAndBack() async {
        for status in [200, 500] {
            let fixture = EpochFixture()
            defer { fixture.close() }
            let store = fixture.store
            let conversationID = store.selectedConversationID
            let oldApply = Task { await store.applyPendingPromptChanges() }
            await fulfillment(of: [fixture.applyStarted], timeout: 2)
            await fixture.select("B")
            await store.reloadHistory()
            await fixture.select(conversationID)
            await store.reloadHistory()
            let currentEpoch = store.conversationEpochId

            fixture.applyStarted = XCTestExpectation(description: "New Apply reached the API")
            let newApply = Task { await store.applyPendingPromptChanges() }
            await fulfillment(of: [fixture.applyStarted], timeout: 2)
            store.error = "Current selection's error"
            fixture.finishApply(status: status)
            await oldApply.value

            XCTAssertEqual(store.conversationEpochId, currentEpoch)
            XCTAssertEqual(store.pendingPromptChanges, true)
            XCTAssertEqual(store.error, "Current selection's error")
            XCTAssertTrue(store.promptRefreshPending)
            fixture.finishApply()
            await newApply.value
            XCTAssertFalse(store.promptRefreshPending)
        }
    }

    func testEpochReadCannotPublishAfterSwitchingAwayAndBack() async {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        let conversationID = store.selectedConversationID
        fixture.holdNextEpoch = true
        let reload = Task { await store.reloadConversationEpoch() }
        await fulfillment(of: [fixture.epochStarted], timeout: 2)
        await fixture.select("B")
        await fixture.select(conversationID)
        await store.reloadHistory()
        let currentEpoch = store.conversationEpochId

        fixture.finishEpoch()
        await reload.value

        XCTAssertEqual(store.conversationEpochId, currentEpoch)
        XCTAssertEqual(store.pendingPromptChanges, true)
    }

    func testCurrentApplyRefreshesEpochWithoutReplacingHistory() async {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        await store.reloadHistory()
        let history = store.messages
        let apply = Task { await store.applyPendingPromptChanges() }
        await fulfillment(of: [fixture.applyStarted], timeout: 2)
        XCTAssertTrue(store.promptRefreshPending)
        fixture.pending = false
        fixture.epochOverride = "fresh-epoch"
        fixture.historyContent = "Remote history"

        fixture.finishApply()
        await apply.value

        XCTAssertEqual(store.conversationEpochId, "fresh-epoch")
        XCTAssertEqual(store.pendingPromptChanges, false)
        XCTAssertFalse(store.promptRefreshPending)
        XCTAssertNil(store.error)
        XCTAssertEqual(store.messages, history)
    }

    func testCurrentApplyFailureRemainsVisibleAndAllowsRetry() async {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        let apply = Task { await store.applyPendingPromptChanges() }
        await fulfillment(of: [fixture.applyStarted], timeout: 2)

        fixture.finishApply(status: 500)
        await apply.value

        XCTAssertEqual(store.error, "Could not apply prompt changes: Server returned HTTP 500")
        XCTAssertEqual(store.pendingPromptChanges, true)
        XCTAssertFalse(store.promptRefreshPending)
        XCTAssertTrue(store.canApplyPromptChanges)
    }

    func testIdlePollingUpdatesPendingChangesWithoutReplacingHistoryOrDraft() async {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        fixture.pending = false
        await store.reloadHistory()
        let history = store.messages
        store.composerText = "Unsent draft"
        fixture.historyContent = "Remote history"

        fixture.pending = true
        await store.refreshAutonomy()
        XCTAssertEqual(store.pendingPromptChanges, true)
        XCTAssertTrue(store.canApplyPromptChanges)

        fixture.pending = false
        await store.refreshAutonomy()
        XCTAssertEqual(store.pendingPromptChanges, false)
        XCTAssertEqual(store.messages, history)
        XCTAssertEqual(store.composerText, "Unsent draft")
    }

    func testSavingDinoFileUpdatesPendingChangesWithoutReplacingHistory() async {
        let fixture = EpochFixture()
        defer { fixture.close() }
        let store = fixture.store
        fixture.pending = false
        await store.reloadHistory()
        await store.loadDinoPanel()
        let history = store.messages
        fixture.historyContent = "Remote history"

        let saved = await store.saveDinoFile(.soul, content: "Changed instructions")

        XCTAssertTrue(saved)
        XCTAssertEqual(store.pendingPromptChanges, true)
        XCTAssertTrue(store.canApplyPromptChanges)
        XCTAssertEqual(store.messages, history)
    }
}

/// Exercises AppStore actions through the real API client, with controlled HTTP completion.
@MainActor
private final class EpochFixture {
    let store = AppStore()
    var applyStarted = XCTestExpectation(description: "Apply reached the API")
    let epochStarted = XCTestExpectation(description: "Epoch read reached the API")
    var holdNextEpoch = false
    var pending = true
    var epochOverride: String?
    var historyContent = "Stored history"
    private let host = "epoch-\(UUID().uuidString.lowercased()).example"
    private let session: URLSession
    private var applies: [EpochURLProtocol] = []
    private var heldEpoch: EpochURLProtocol?

    init() {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [EpochURLProtocol.self]
        session = URLSession(configuration: configuration)
        EpochURLProtocol.register(for: host) { [weak self] request in
            Task { @MainActor in self?.receive(request) }
        }
        store.api = APIClient(baseURL: "http://\(host)", secretHex: String(repeating: "0", count: 64), session: session)
        store.booted = true
        store.conversationEpochId = "epoch-A"
        store.pendingPromptChanges = true
    }

    func select(_ id: String) async {
        // Selection's socket is outside this HTTP test seam. Load history explicitly below.
        let api = store.api
        store.api = nil
        store.selectConversation(id: id)
        let deadline = Date().addingTimeInterval(2)
        while store.historyLoading, Date() < deadline { await Task.yield() }
        XCTAssertFalse(store.historyLoading, "Selection's disconnected history load did not settle")
        store.api = api
    }

    func finishApply(status: Int = 200) {
        guard !applies.isEmpty else {
            XCTFail("No Apply request reached the API")
            return
        }
        applies.removeFirst().respond(status, #"{"status":"refreshed","epochId":"stale-epoch-A"}"#)
    }

    func finishEpoch() {
        guard let heldEpoch else {
            XCTFail("No Epoch read reached the API")
            return
        }
        heldEpoch.respond(200, #"{"id":"desktop","messages":[],"epochId":"stale-epoch","pendingChanges":false}"#)
        self.heldEpoch = nil
    }

    func close() {
        store.shutdown()
        session.invalidateAndCancel()
        EpochURLProtocol.unregister(host)
    }

    private func receive(_ request: EpochURLProtocol) {
        let path = request.request.url!.path
        if path.hasSuffix("/refresh-prompt") {
            applies.append(request)
            applyStarted.fulfill()
        } else if path == "/api/system/soul-memory/file", request.request.httpMethod == "PATCH" {
            pending = true
            request.respond(200, Self.soul)
        } else if path == "/api/system/soul-memory" {
            request.respond(200, """
                {"memory":\(Self.soul),"soul":\(Self.soul),"identityFiles":[],
                 "dailyFiles":[],"injectedContext":[],"truncationWarnings":[]}
                """)
        } else if path == "/api/skills" {
            request.respond(200, #"{"items":[]}"#)
        } else if path.hasPrefix("/api/conversations/") {
            if holdNextEpoch, request.request.url?.query == "pending=true" {
                holdNextEpoch = false
                heldEpoch = request
                epochStarted.fulfill()
                return
            }
            let id = path.components(separatedBy: "/").last!
            let epoch = epochOverride ?? "epoch-\(id)"
            request.respond(200, """
                {"id":"\(id)","messages":[{"id":"message-\(id)","role":"user","content":"\(historyContent)"}],
                 "epochId":"\(epoch)","pendingChanges":\(pending)}
                """)
        } else {
            request.respond(404, "{}")
        }
    }

    private static let soul = """
        {"name":"SOUL.md","path":"/test/SOUL.md","exists":true,
         "sizeBytes":12,"lineCount":1,"content":"Instructions"}
        """
}

private final class EpochURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (EpochURLProtocol) -> Void
    private static let lock = NSLock()
    private static var handlers: [String: Handler] = [:]

    static func register(for host: String, handler: @escaping Handler) {
        lock.lock()
        defer { lock.unlock() }
        handlers[host] = handler
    }

    static func unregister(_ host: String) {
        lock.lock()
        defer { lock.unlock() }
        handlers[host] = nil
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let handler = request.url?.host.flatMap { Self.handlers[$0] }
        Self.lock.unlock()
        if let handler { handler(self) }
        else { client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse)) }
    }

    func respond(_ status: Int, _ body: String) {
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil,
                                       headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
