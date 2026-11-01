import CryptoKit
import Foundation
import XCTest
@testable import RushDinoCore

final class OpenUIPanelTests: XCTestCase {
    func testConversationHistoryKeepsTypedPanelAndFallbackInTheAgentTurn() throws {
        let panel = try panelFixture()
        let richContent = try JSONSerialization.data(withJSONObject: [
            "fallbackText": "3 tasks · 2 complete",
            "blocks": [["type": "openui", "panel": try jsonObject(panel)]],
        ])
        let history = try JSONSerialization.data(withJSONObject: [
            "id": "desktop",
            "messages": [[
                "id": "assistant-1", "role": "assistant", "content": "3 tasks · 2 complete",
                "rich_content": try XCTUnwrap(JSONSerialization.jsonObject(with: richContent) as? [String: Any]),
            ]],
        ])

        let detail = try JSONDecoder().decode(ConversationDetail.self, from: history)
        let message = try XCTUnwrap(detail.messages.first)
        XCTAssertEqual(message.panel, panel)
        XCTAssertEqual(message.content, "3 tasks · 2 complete")
        guard case .agent(let turn)? = ChatTranscript.turns(detail.messages).first else {
            return XCTFail("expected an agent turn")
        }
        XCTAssertEqual(turn.text, "3 tasks · 2 complete")
        XCTAssertEqual(turn.segments.compactMap { segment -> PanelDocument? in
            guard case .text(let message) = segment else { return nil }
            return message.panel
        }, [panel])

        var changedPanel = panel
        changedPanel.sourceHash = String(repeating: "0", count: 64)
        let changedMessage = ChatMessage(role: .assistant, content: message.content, id: message.id, panel: changedPanel)
        XCTAssertNotEqual(message, changedMessage)
    }

    func testAssistantSocketCompletionKeepsTypedPanelAndMessageIdentity() throws {
        let panel = try panelFixture()
        let frame = try JSONSerialization.data(withJSONObject: [
            "type": "assistant_message", "run_id": "run-1", "message_id": "assistant-2",
            "content": panel.fallbackText,
            "rich_content": ["fallbackText": panel.fallbackText, "blocks": [["type": "openui", "panel": try jsonObject(panel)]]],
        ])

        guard case .completed(let message, let runId)? = ChatSocket.parse(frame) else {
            return XCTFail("expected a completed assistant message")
        }
        XCTAssertEqual(runId, "run-1")
        XCTAssertEqual(message?.id, "assistant-2")
        XCTAssertEqual(message?.panel, panel)
        XCTAssertEqual(message?.content, panel.fallbackText)
    }

    func testUnsupportedOrUnknownRichBlocksKeepTheServerFallback() throws {
        let panel = try panelFixture()
        let rich = try JSONSerialization.data(withJSONObject: [
            "fallbackText": "Complete task summary",
            "blocks": [
                ["type": "openui", "panel": try jsonObject(panel)],
                ["type": "future_block", "payload": ["private": "value"]],
            ],
        ])
        let decoded = try JSONDecoder().decode(RichContent.self, from: rich)
        XCTAssertEqual(decoded.markdown, "Complete task summary")
        XCTAssertEqual(decoded.panel, panel)
    }

    func testPanelEncodingPreservesNullScopeRequiredByTheRenderer() throws {
        let panel = try panelFixture()
        let encoded = try JSONEncoder().encode(panel)
        let object = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])

        XCTAssertTrue(object.keys.contains("scopeProjectId"))
        XCTAssertTrue(object["scopeProjectId"] is NSNull)
    }

    func testNativeBridgeRequiresCurrentIdentitySequenceShapeAndAdmittedAction() throws {
        let panel = try panelFixture()
        let stateEvent: JSONValue = .object([
            "protocolVersion": .number(1), "panelId": .string(panel.panelId),
            "generationId": .string("generation-1"), "eventId": .number(1),
            "type": .string("stateChanged"),
            "body": .object(["state": .object([
                "filter": .string("open"), "sort": .string("status"), "reviewed": .bool(true),
            ])]),
        ])

        XCTAssertEqual(
            PanelBridgeValidator.validate(
                stateEvent, panel: panel, generationId: "generation-1", lastEventId: 0
            ),
            .stateChanged(PanelState(filter: "open", sort: .status, reviewed: true))
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            stateEvent, panel: panel, generationId: "old-generation", lastEventId: 0
        ))
        XCTAssertNil(PanelBridgeValidator.validate(
            stateEvent, panel: panel, generationId: "generation-1", lastEventId: 1
        ))

        let unadmittedAction = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: 2,
            type: "openEntity", body: ["actionId": "not-admitted"]
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            unadmittedAction, panel: panel, generationId: "generation-1", lastEventId: 1
        ))

        let malformedState = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: 2,
            type: "stateChanged", body: ["state": ["filter": "open", "sort": "random", "reviewed": true]]
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            malformedState, panel: panel, generationId: "generation-1", lastEventId: 1
        ))

        let unknownFilter = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: 2,
            type: "stateChanged", body: ["state": ["filter": "closed", "sort": "status", "reviewed": true]]
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            unknownFilter, panel: panel, generationId: "generation-1", lastEventId: 1
        ))

        let longStatus = String(repeating: "x", count: 300)
        let longStatusPanel = try panelFixture(status: longStatus)
        let longFilter = bridgeEvent(
            panel: longStatusPanel, generation: "generation-1", eventId: 1,
            type: "stateChanged", body: ["state": ["filter": longStatus, "sort": "status", "reviewed": true]]
        )
        XCTAssertEqual(
            PanelBridgeValidator.validate(
                longFilter, panel: longStatusPanel, generationId: "generation-1", lastEventId: 0
            ),
            .stateChanged(PanelState(filter: longStatus, sort: .status, reviewed: true))
        )

        let longActionPanel = try panelFixture(rowID: String(repeating: "t", count: 300))
        let longAction = bridgeEvent(
            panel: longActionPanel, generation: "generation-1", eventId: 1,
            type: "openEntity", body: ["actionId": "tasks:\(String(repeating: "t", count: 300))"]
        )
        XCTAssertEqual(
            PanelBridgeValidator.validate(
                longAction, panel: longActionPanel, generationId: "generation-1", lastEventId: 0
            ),
            .openEntity(actionID: "tasks:\(String(repeating: "t", count: 300))")
        )

        let ready = bridgeEvent(panel: panel, generation: "generation-1", eventId: 1, type: "ready", body: [:])
        XCTAssertEqual(
            PanelBridgeValidator.validate(ready, panel: panel, generationId: "generation-1", lastEventId: 0),
            .ready
        )
        let readyWithBody = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: 1, type: "ready", body: ["unexpected": true]
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            readyWithBody, panel: panel, generationId: "generation-1", lastEventId: 0
        ))

        let largestSafeEventID = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: 9_007_199_254_740_991, type: "ready", body: [:]
        )
        XCTAssertEqual(
            PanelBridgeValidator.validate(
                largestSafeEventID, panel: panel, generationId: "generation-1", lastEventId: 0
            ),
            .ready
        )
        let unsafeEventID = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: Int.max, type: "ready", body: [:]
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            unsafeEventID, panel: panel, generationId: "generation-1", lastEventId: 0
        ))

        let oversized = bridgeEvent(
            panel: panel, generation: "generation-1", eventId: 2,
            type: "fallback", body: ["reason": String(repeating: "x", count: 9_000)]
        )
        XCTAssertNil(PanelBridgeValidator.validate(
            oversized, panel: panel, generationId: "generation-1", lastEventId: 1
        ))
    }

    func testPanelStateWritesSerializeAndKeepOnlyTheLatestQueuedChange() async throws {
        let panel = try panelFixture()
        let initial = PanelStateResponse(sourceHash: panel.sourceHash, version: 0, values: .initial)
        let transport = PanelWriteGate()
        let writer = PanelStateWriteQueue(
            panel: panel,
            initial: initial,
            save: { version, values in try await transport.save(version: version, values: values) },
            reload: { try await transport.reload() }
        )

        let firstState = PanelState(filter: "open", sort: .name, reviewed: false)
        let latestState = PanelState(filter: "open", sort: .status, reviewed: true)
        let firstWrite = Task { await writer.enqueue(firstState) }
        await transport.waitForSaveCount(1)
        let queued = await writer.enqueue(latestState)
        XCTAssertEqual(queued, .queued)

        await transport.resolveNext(with: PanelStateResponse(
            sourceHash: panel.sourceHash, version: 1, values: firstState
        ))
        await transport.waitForSaveCount(2)
        let requests = await transport.savedRequests()
        XCTAssertEqual(requests, [
            .init(version: 0, values: firstState), .init(version: 1, values: latestState),
        ])
        await transport.resolveNext(with: PanelStateResponse(
            sourceHash: panel.sourceHash, version: 2, values: latestState
        ))
        let finalOutcome = await firstWrite.value
        XCTAssertEqual(finalOutcome, .saved(PanelStateResponse(
            sourceHash: panel.sourceHash, version: 2, values: latestState
        )))
    }

    func testPanelStateConflictReloadsRemoteValuesAndDropsQueuedWrites() async throws {
        let panel = try panelFixture()
        let remote = PanelStateResponse(
            sourceHash: panel.sourceHash, version: 7,
            values: PanelState(filter: "open", sort: .status, reviewed: true)
        )
        let transport = PanelWriteGate(conflict: remote)
        let writer = PanelStateWriteQueue(
            panel: panel,
            initial: PanelStateResponse(sourceHash: panel.sourceHash, version: 0, values: .initial),
            save: { version, values in try await transport.save(version: version, values: values) },
            reload: { try await transport.reload() }
        )

        let stale = PanelState(filter: "all", sort: .name, reviewed: false)
        let result = await writer.enqueue(stale)
        XCTAssertEqual(result, .conflict(remote))
        let requestsBeforeRetry = await transport.savedRequests()
        XCTAssertEqual(requestsBeforeRetry, [.init(version: 0, values: stale)])
        let retried = await writer.enqueue(remote.values)
        XCTAssertEqual(retried, .saved(PanelStateResponse(
            sourceHash: panel.sourceHash, version: 8, values: remote.values
        )))
        let allRequests = await transport.savedRequests()
        XCTAssertEqual(allRequests.map(\.version), [0, 7])
    }

    func testPanelAPIUsesSignedContractPathsAndReturnsConflictStatus() async throws {
        let host = "openui-\(UUID().uuidString.lowercased()).example"
        let requests = CapturedRequests()
        OpenUIURLProtocol.register(for: host) { request in
            await requests.append(request)
            let path = request.url?.path ?? ""
            if path.hasSuffix("/state"), request.httpMethod == "GET" {
                return Self.response(200, #"{"sourceHash":"hash-1","version":0,"values":{"filter":"all","sort":"name","reviewed":false}}"#)
            }
            if path.hasSuffix("/state"), request.httpMethod == "PUT" {
                if JSONValue.parse(try Self.body(of: request))["expectedVersion"]?.intValue == 1 {
                    return Self.response(409, #"{"error":"panel_state_conflict"}"#)
                }
                return Self.response(200, #"{"sourceHash":"hash-1","version":1,"values":{"filter":"open","sort":"status","reviewed":true}}"#)
            }
            return Self.response(200, #"{"kind":"openEntity","entityType":"task","entityId":"task-7"}"#)
        }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [OpenUIURLProtocol.self]
        let api = APIClient(
            baseURL: "http://\(host)", secretHex: String(repeating: "a", count: 64),
            session: URLSession(configuration: configuration)
        )

        let initial = try await api.getPanelState(conversationID: "conv-1", messageID: "message 1", panelID: "panel/1")
        XCTAssertEqual(initial.values, .initial)
        let saved = try await api.savePanelState(
            conversationID: "conv-1", messageID: "message 1", panelID: "panel/1",
            sourceHash: "hash-1", expectedVersion: 0,
            values: PanelState(filter: "open", sort: .status, reviewed: true)
        )
        XCTAssertEqual(saved.version, 1)
        let action = try await api.performPanelAction(
            conversationID: "conv-1", messageID: "message 1", panelID: "panel/1",
            sourceHash: "hash-1", actionID: "tasks:task-7"
        )
        XCTAssertEqual(action.entityId, "task-7")
        do {
            _ = try await api.savePanelState(
                conversationID: "conv-1", messageID: "message 1", panelID: "panel/1",
                sourceHash: "hash-1", expectedVersion: 1, values: .initial
            )
            XCTFail("expected the stale update to return HTTP 409")
        } catch let error as APIError {
            XCTAssertEqual(error.statusCode, 409)
        }

        let captured = await requests.all()
        XCTAssertEqual(captured.map(\.httpMethod), ["GET", "PUT", "POST", "PUT"])
        XCTAssertTrue(captured.allSatisfy {
            $0.value(forHTTPHeaderField: "Authorization") != nil
                && $0.url?.absoluteString.contains("/api/conversations/conv-1/messages/message%201/panels/panel%2F1/") == true
        })
        XCTAssertEqual(JSONValue.parse(try Self.body(of: captured[1]))["expectedVersion"]?.intValue, 0)
        XCTAssertEqual(JSONValue.parse(try Self.body(of: captured[2]))["actionId"]?.stringValue, "tasks:task-7")
    }

    private func panelFixture(rowID: String = "task-7", status: String = "open") throws -> PanelDocument {
        let source = #"root = Panel([Text("3 tasks · 2 complete"), Metrics("tasks"), DataTable("tasks"), BarChart("tasks"), Checklist()])"#
        let digest = SHA256.hash(data: Data(source.utf8)).map { String(format: "%02x", $0) }.joined()
        let object: [String: Any] = [
            "version": 1, "libraryId": "rushdino", "libraryVersion": "1", "panelId": "panel-1",
            "source": source, "sourceHash": digest, "snapshotAt": "2026-10-16T00:00:00Z",
            "fallbackText": "3 tasks · 2 complete", "scopeProjectId": NSNull(),
            "dataBindings": ["tasks": [
                "title": "Tasks", "entityType": "task",
                "rows": [["id": rowID, "label": "Ship panel", "status": status]],
                "counts": [["label": "Open", "value": 1]],
            ]],
            "actions": [["id": "tasks:\(rowID)", "label": "Open task", "entityType": "task", "entityId": rowID]],
        ]
        return try JSONDecoder().decode(PanelDocument.self, from: JSONSerialization.data(withJSONObject: object))
    }

    private func jsonObject<T: Encodable>(_ value: T) throws -> Any {
        try JSONSerialization.jsonObject(with: JSONEncoder().encode(value))
    }

    private func bridgeEvent(panel: PanelDocument, generation: String, eventId: Int, type: String, body: [String: Any]) -> JSONValue {
        let object: [String: Any] = [
            "protocolVersion": 1, "panelId": panel.panelId, "generationId": generation,
            "eventId": eventId, "type": type, "body": body,
        ]
        return JSONValue.parse((try? JSONSerialization.data(withJSONObject: object)) ?? Data())
    }

    private static func response(_ status: Int, _ body: String) -> (HTTPURLResponse, Data) {
        (
            HTTPURLResponse(
                url: URL(string: "http://localhost")!, statusCode: status, httpVersion: nil,
                headerFields: ["Content-Type": "application/json"]
            )!,
            Data(body.utf8)
        )
    }

    private static func body(of request: URLRequest) throws -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = buffer.withUnsafeMutableBufferPointer { stream.read($0.baseAddress!, maxLength: $0.count) }
            if count == 0 { return data }
            if count < 0 { throw stream.streamError ?? URLError(.cannotDecodeContentData) }
            data.append(contentsOf: buffer.prefix(count))
        }
    }
}

private actor PanelWriteGate {
    struct Request: Equatable, Sendable {
        let version: Int
        let values: PanelState
    }

    private var requests: [Request] = []
    private var waiters: [Int: CheckedContinuation<Void, Never>] = [:]
    private var replies: [CheckedContinuation<PanelStateResponse, Error>] = []
    private let conflict: PanelStateResponse?

    init(conflict: PanelStateResponse? = nil) { self.conflict = conflict }

    func save(version: Int, values: PanelState) async throws -> PanelStateResponse {
        requests.append(Request(version: version, values: values))
        waiters.removeValue(forKey: requests.count)?.resume()
        if let conflict {
            if requests.count == 1 {
                throw APIError(message: "Server returned HTTP 409", statusCode: 409)
            }
            return PanelStateResponse(
                sourceHash: conflict.sourceHash, version: conflict.version + 1, values: values
            )
        }
        return try await withCheckedThrowingContinuation { replies.append($0) }
    }

    func reload() async throws -> PanelStateResponse {
        guard let conflict else { throw APIError(message: "No conflict fixture") }
        return conflict
    }

    func waitForSaveCount(_ count: Int) async {
        guard requests.count < count else { return }
        await withCheckedContinuation { waiters[count] = $0 }
    }

    func resolveNext(with response: PanelStateResponse) {
        replies.removeFirst().resume(returning: response)
    }

    func savedRequests() -> [Request] { requests }
}

private actor CapturedRequests {
    private var requests: [URLRequest] = []
    func append(_ request: URLRequest) { requests.append(request) }
    func all() -> [URLRequest] { requests }
}

private final class OpenUIURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = (URLRequest) async throws -> (HTTPURLResponse, Data)
    private static let lock = NSLock()
    private static var handlers: [String: Handler] = [:]

    static func register(for host: String, handler: @escaping Handler) {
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
        Task {
            do {
                let (response, data) = try await handler(request)
                client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: data)
                client?.urlProtocolDidFinishLoading(self)
            } catch {
                client?.urlProtocol(self, didFailWithError: error)
            }
        }
    }

    override func stopLoading() {}
}

final class OpenUIPanelExplanationTests: XCTestCase {
    private func panel(fallback: String) throws -> PanelDocument {
        let source = #"root = Panel([Text("Overview")])"#
        let hash = SHA256.hash(data: Data(source.utf8)).map { String(format: "%02x", $0) }.joined()
        return try JSONDecoder().decode(PanelDocument.self, from: JSONSerialization.data(withJSONObject: [
            "version": 1, "libraryId": "rushdino", "libraryVersion": "1", "panelId": "p",
            "source": source, "sourceHash": hash, "snapshotAt": "2026-10-16T00:00:00Z",
            "fallbackText": fallback, "scopeProjectId": NSNull(), "dataBindings": [:], "actions": [],
        ]))
    }

    func testExplanationDropsTheAppendedServerSnapshot() throws {
        let panel = try panel(fallback: "Projects: 2\n- Alpha (active)")
        XCTAssertEqual(panel.explanation(in: "Here is the overview.\n\nProjects: 2\n- Alpha (active)"), "Here is the overview.")
        XCTAssertEqual(panel.explanation(in: "Projects: 2\n- Alpha (active)"), "")
        XCTAssertEqual(panel.explanation(in: "An unrelated reply."), "An unrelated reply.")
    }
}
