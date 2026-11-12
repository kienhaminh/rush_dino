import Foundation
import XCTest
@testable import RushDinoCore

final class TraceModelsTests: XCTestCase {
    private func span(
        _ id: String,
        parent: String?,
        kind: String,
        status: String = "ok",
        failureClass: String? = nil,
        attributes: String = "null",
        startedAt: String = "2026-09-26T10:00:00Z"
    ) -> String {
        let parentJSON = parent.map { "\"\($0)\"" } ?? "null"
        let failureJSON = failureClass.map { "\"\($0)\"" } ?? "null"
        return """
        {"spanId":"\(id)","traceId":"trace_work_1","parentSpanId":\(parentJSON),"kind":"\(kind)",
         "name":"\(id)","status":"\(status)","conversationId":null,"workflowId":"work_1",
         "nodeAttemptId":null,"cronJobId":null,"projectId":null,"agentId":null,"epochId":null,
         "failureClass":\(failureJSON),"attributes":\(attributes),"retentionPin":false,
         "provider":null,"model":null,"authMethod":null,"promptTokens":null,"completionTokens":null,
         "cacheReadTokens":null,"cacheWriteTokens":null,"costMicroUsd":null,"durationMs":null,
         "inputExcerpt":null,"outputExcerpt":null,"startedAt":"\(startedAt)","endedAt":null}
        """
    }

    func testListDecodesRootsAndTotals() throws {
        let json = #"""
        {"items":[{"traceId":"t1","rootSpanId":"s1","kind":"request","name":"request","status":"error",
          "failureClass":"provider_error","cronJobId":null,"conversationId":"desktop","workflowId":null,
          "agentId":null,"provider":"ollama","model":"gpt-5.4","promptTokens":2000,"completionTokens":50,
          "cacheReadTokens":1536,"cacheWriteTokens":0,"costMicroUsd":2294,"durationMs":612,
          "startedAt":"2026-09-26T10:00:00Z","endedAt":"2026-09-26T10:00:01Z","spanCount":4},
         {"traceId":"t2","rootSpanId":"s2","kind":"workflow_run","name":"cron: nightly","status":"running",
          "cronJobId":"job_1","workflowId":"work_1","promptTokens":0,"completionTokens":0,"cacheReadTokens":0,
          "cacheWriteTokens":0,"costMicroUsd":0,"startedAt":"2026-09-26T10:00:00Z","spanCount":1}],
         "total":2,"limit":50,"offset":0}
        """#
        let list = try JSONDecoder().decode(TraceListResponse.self, from: Data(json.utf8))
        XCTAssertEqual(list.total, 2)
        XCTAssertEqual(list.items.map(\.id), ["t1", "t2"])
        XCTAssertEqual(list.items[0].status, .error)
        XCTAssertEqual(list.items[0].failureClass, .providerError)
        XCTAssertEqual(list.items[0].costMicroUsd, 2294)
        XCTAssertEqual(list.items[1].kind, .workflowRun)
        XCTAssertEqual(list.items[1].cronJobId, "job_1")
        XCTAssertNil(list.items[1].durationMs)
        XCTAssertNil(list.items[1].failureClass)
    }

    func testEverySpanKindDecodes() throws {
        let expected: [String: TraceSpanKind] = [
            "request": .request, "workflow_run": .workflowRun, "node_attempt": .nodeAttempt,
            "delegation": .delegation, "agent_run": .agentRun, "llm_call": .llmCall,
            "tool_call": .toolCall, "control": .control, "verifier": .unknown("verifier"),
            "command": .command, "script": .script, "process": .process, "verification": .verification,
        ]
        for (raw, kind) in expected {
            let decoded = try JSONDecoder().decode(TraceSpan.self, from: Data(span("s", parent: nil, kind: raw).utf8))
            XCTAssertEqual(decoded.kind, kind, raw)
            XCTAssertEqual(decoded.kind.rawValue, raw)
        }
        XCTAssertEqual(TraceSpanKind.verification.label, "Verification")
    }

    func testLegacyCodingAgentRunDecodesAsAgentRun() throws {
        let decoded = try JSONDecoder().decode(
            TraceSpan.self, from: Data(span("s", parent: nil, kind: "coding_agent_run").utf8))
        XCTAssertEqual(decoded.kind, .agentRun)
        XCTAssertEqual(decoded.kind.label, "Agent run")
    }

    func testEveryFailureClassAndStatusDecodes() throws {
        let expected: [String: TraceFailureClass] = [
            "tool_error": .toolError, "timeout": .timeout, "provider_error": .providerError,
            "budget_exceeded": .budgetExceeded, "loop_stall": .loopStall,
            "retries_exhausted": .retriesExhausted, "cancelled": .cancelled, "killed": .killed,
            "agent_paused": .unknown("agent_paused"),
        ]
        for (raw, failure) in expected {
            let json = span("s", parent: nil, kind: "node_attempt", status: "error", failureClass: raw)
            let decoded = try JSONDecoder().decode(TraceSpan.self, from: Data(json.utf8))
            XCTAssertEqual(decoded.failureClass, failure, raw)
            XCTAssertEqual(decoded.failureClass?.rawValue, raw)
        }
        for (raw, status) in ["ok": TraceStatus.ok, "error": .error, "running": .running, "queued": .unknown("queued")] {
            let decoded = try JSONDecoder().decode(TraceSpan.self, from: Data(span("s", parent: nil, kind: "request", status: raw).utf8))
            XCTAssertEqual(decoded.status, status)
        }
    }

    func testSpanWithOnlyIdentityFieldsDecodes() throws {
        let json = #"""
        {"spanId":"s","traceId":"t","kind":"tool_call","name":"message","status":"ok",
         "durationMs":3,"inputExcerpt":"{}","outputExcerpt":"sent","startedAt":"2026-09-26T10:00:00Z"}
        """#
        let decoded = try JSONDecoder().decode(TraceSpan.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.kind, .toolCall)
        XCTAssertNil(decoded.parentSpanId)
        XCTAssertNil(decoded.promptTokens)
        XCTAssertFalse(decoded.retentionPin)
        XCTAssertEqual(decoded.durationMs, 3)
    }

    func testRootCauseFollowsCausedBySpanIdAcrossLevels() throws {
        let detail = try decodeDetail(root: """
        {"span":\(span("run", parent: nil, kind: "workflow_run", status: "error", failureClass: "retries_exhausted",
                       attributes: #"{"workflowId":"work_1","causedBySpanId":"a2"}"#)),
         "children":[
           {"span":\(span("a1", parent: "run", kind: "node_attempt", status: "error", failureClass: "tool_error",
                          startedAt: "2026-09-26T10:00:01Z")),"children":[]},
           {"span":\(span("a2", parent: "run", kind: "node_attempt", status: "error", failureClass: "timeout",
                          attributes: #"{"causedBySpanId":"llm"}"#, startedAt: "2026-09-26T10:00:02Z")),
            "children":[{"span":\(span("llm", parent: "a2", kind: "llm_call", status: "error",
                                       failureClass: "timeout")),"children":[]}]}]}
        """)
        XCTAssertEqual(detail.rootCauseSpanID, "llm")
        XCTAssertEqual(detail.failurePath, ["run", "a2", "llm"])
        XCTAssertEqual(detail.node(id: "a2")?.span.attributes?["causedBySpanId"]?.stringValue, "llm")
        XCTAssertNil(detail.node(id: "llm")?.outlineChildren)
        XCTAssertEqual(detail.node(id: "run")?.outlineChildren?.count, 2)
    }

    func testRootCauseFallsBackToFirstFailingChild() throws {
        let detail = try decodeDetail(root: """
        {"span":\(span("req", parent: nil, kind: "request", status: "error")),
         "children":[
           {"span":\(span("ok", parent: "req", kind: "llm_call")),"children":[]},
           {"span":\(span("tool", parent: "req", kind: "tool_call", status: "error", failureClass: "tool_error")),
            "children":[]}]}
        """)
        XCTAssertEqual(detail.failurePath, ["req", "tool"])
        XCTAssertEqual(detail.rootCauseSpanID, "tool")
    }

    func testCausedBySpanIdPointingOutsideChildrenFallsBack() throws {
        let detail = try decodeDetail(root: """
        {"span":\(span("req", parent: nil, kind: "request", status: "error",
                       attributes: #"{"causedBySpanId":"gone"}"#)),
         "children":[{"span":\(span("tool", parent: "req", kind: "tool_call", status: "error")),"children":[]}]}
        """)
        XCTAssertEqual(detail.failurePath, ["req", "tool"])
    }

    func testHealthyTraceHasNoFailurePath() throws {
        let detail = try decodeDetail(root: """
        {"span":\(span("req", parent: nil, kind: "request")),
         "children":[{"span":\(span("llm", parent: "req", kind: "llm_call")),"children":[]}]}
        """)
        XCTAssertEqual(detail.failurePath, [])
        XCTAssertNil(detail.rootCauseSpanID)
        XCTAssertNil(detail.node(id: "missing"))
    }

    func testTraceWithoutRootDecodes() throws {
        let json = #"{"traceId":"t","root":null,"spans":[]}"#
        let detail = try JSONDecoder().decode(TraceDetail.self, from: Data(json.utf8))
        XCTAssertNil(detail.root)
        XCTAssertEqual(detail.failurePath, [])
    }

    func testQueryPathEncodesOnlySetFilters() {
        XCTAssertEqual(TraceQuery().path, "/api/traces?limit=50")
        var query = TraceQuery(status: .error, conversationId: "a b&c", workflowId: "work_1", limit: 20, offset: 40)
        query.agentId = "coder"
        query.cronJobId = "job_1"
        query.from = Date(timeIntervalSince1970: 0)
        XCTAssertEqual(
            query.path,
            "/api/traces?status=error&conversationId=a%20b%26c&workflowId=work_1&agentId=coder&cronJobId=job_1"
                + "&from=1970-01-01T00%3A00%3A00Z&limit=20&offset=40"
        )
    }

    func testChatMessagesCarryTraceIdIntoTheirTurn() throws {
        let json = #"""
        {"id":"desktop","messages":[
          {"id":"u1","role":"user","content":"hi","created_at":"2026-09-26T10:00:00Z"},
          {"id":"m1","role":"assistant","content":"hello","created_at":"2026-09-26T10:00:01Z","traceId":"t1"},
          {"id":"u2","role":"user","content":"again"},
          {"id":"m2","role":"assistant","content":"no trace"}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        XCTAssertEqual(detail.messages[1].traceId, "t1")
        let turns = ChatTranscript.turns(detail.messages).compactMap { turn -> AgentTurn? in
            if case .agent(let agent) = turn { return agent }
            return nil
        }
        XCTAssertEqual(turns.map(\.traceId), ["t1", nil])
    }

    func testWorkflowAttemptsCarryTheirTraceId() throws {
        let json = #"""
        {"attemptId":"a1","revisionId":"rev_1","nodeId":"build","status":"failed","traceId":"trace_work_1"}
        """#
        let attempt = try JSONDecoder().decode(WorkflowAttempt.self, from: Data(json.utf8))
        XCTAssertEqual(attempt.traceId, "trace_work_1")
    }

    /// `Fixtures/trace_workflow_run.json` is the artifact of the server E2E
    /// `trace_autonomous::workflow_run_trace_classifies_timed_out_attempt_and_points_parent_at_it`.
    func testServerWorkflowRunArtifactOpensOnTheFailingAttempt() throws {
        let url = try XCTUnwrap(Bundle.module.url(forResource: "trace_workflow_run", withExtension: "json", subdirectory: "Fixtures"))
        let artifact = try JSONValue.parse(Data(contentsOf: url))
        func decode<T: Decodable>(_ key: String) throws -> T {
            try JSONDecoder().decode(T.self, from: JSONEncoder().encode(XCTUnwrap(artifact[key])))
        }
        let workflow: WorkflowDetail = try decode("workflow")
        let trace: TraceDetail = try decode("trace")
        let root = try XCTUnwrap(trace.root)

        XCTAssertEqual(root.span.kind, .workflowRun)
        XCTAssertEqual(root.span.status, .error)
        XCTAssertEqual(trace.spans.count, 5)
        XCTAssertEqual(Set(workflow.attempts.compactMap(\.traceId)), [trace.traceId])

        let failed = try XCTUnwrap(workflow.attempts.first { $0.nodeId == "b" })
        let attemptNode = try XCTUnwrap(trace.node(id: failed.attemptId))
        XCTAssertEqual(attemptNode.span.kind, .nodeAttempt)
        XCTAssertEqual(attemptNode.span.failureClass, .timeout)

        let llm = try XCTUnwrap(attemptNode.children.first)
        XCTAssertEqual(llm.span.kind, .llmCall)
        XCTAssertEqual(trace.failurePath, [root.id, failed.attemptId, llm.id])
        XCTAssertEqual(trace.rootCauseSpanID, llm.id)

        let succeeded = try XCTUnwrap(workflow.attempts.first { $0.nodeId == "a" })
        XCTAssertFalse(trace.failurePath.contains(succeeded.attemptId))
        XCTAssertNotNil(trace.node(id: succeeded.attemptId))
    }

    private func decodeDetail(root: String) throws -> TraceDetail {
        let json = #"{"traceId":"trace_work_1","root":"# + root + #","spans":[]}"#
        return try JSONDecoder().decode(TraceDetail.self, from: Data(json.utf8))
    }
}
