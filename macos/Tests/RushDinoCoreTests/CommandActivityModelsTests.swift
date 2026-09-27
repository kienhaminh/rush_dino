import Foundation
import XCTest
@testable import RushDinoCore

/// Failure modes guarded:
/// - a repeated or overlapping event page duplicates steps, or an older
///   page moves the cursor backwards;
/// - an event kind this build does not know (a future JEV decision) fails
///   the whole page instead of showing as an unknown step;
/// - "Cancelled" shows while cleanup is unconfirmed or still running, or
///   stop requested / cleaning up / unknown collapse into one label;
/// - a script that succeeded hides its failed children;
/// - a child without its parent in the page disappears from the tree;
/// - remaining wait shows for a settled execution or goes negative;
/// - reconciliation rewrites the unknown step out of the history;
/// - the socket's notification frame is dropped or carries content;
/// - a recorded effect of an interrupted or succeeded child is not shown.
final class CommandActivityModelsTests: XCTestCase {
    private func state(
        _ cursor: Int,
        _ execution: String,
        _ state: String,
        version: Int,
        parent: String? = nil,
        kind: String = "process",
        cleanup: String? = nil,
        stopRequestedAt: String? = nil,
        outcome: String? = nil,
        deadlineAt: String = "2026-09-27T10:05:00Z",
        exitCode: Int? = nil
    ) -> String {
        let parentJSON = parent.map { "\"\($0)\"" } ?? "null"
        let quoted = { (value: String?) in value.map { "\"\($0)\"" } ?? "null" }
        return """
        {"cursor":\(cursor),"kind":"execution.state","executionId":"\(execution)","parentExecutionId":\(parentJSON),
         "invocationId":"inv_\(execution)","requestId":"req_\(execution)","commandId":null,"state":"\(state)",
         "detail":{"kind":"\(kind)","mode":"oneshot","state":"\(state)","version":\(version),
           "cleanup":\(quoted(cleanup)),"stopRequestedAt":\(quoted(stopRequestedAt)),"stopReason":null,
           "outcome":\(quoted(outcome)),"exitCode":\(exitCode.map(String.init) ?? "null"),"exitSignal":null,
           "deadlineAt":"\(deadlineAt)","policySha256":"ab12","helperSha256":"cd34","backend":"process_supervisor"},
         "traceId":"trace_1","spanId":"\(execution)","createdAt":"2026-09-27T10:00:0\(cursor % 10)Z"}
        """
    }

    private func call(_ cursor: Int, script: String, sequence: Int, command: String, status: String,
                      child: String? = nil, errorCode: String? = nil) -> String {
        """
        {"cursor":\(cursor),"kind":"script.call","executionId":\(child.map { "\"\($0)\"" } ?? "null"),
         "parentExecutionId":"\(script)","invocationId":null,"requestId":"\(script):\(sequence)",
         "commandId":"\(command)","state":"\(status)",
         "detail":{"sequence":\(sequence),"commandId":"\(command)","status":"\(status)",
           "errorCode":\(errorCode.map { "\"\($0)\"" } ?? "null"),"childExecutionId":\(child.map { "\"\($0)\"" } ?? "null"),
           "replayed":false,"recovered":null},
         "traceId":"trace_1","spanId":"\(script)","createdAt":"2026-09-27T10:00:00Z"}
        """
    }

    private func page(_ events: [String], next: Int, hasMore: Bool = false) throws -> CommandEventPage {
        let json = #"{"taskId":"task_1","events":["# + events.joined(separator: ",")
            + #"],"nextCursor":\#(next),"hasMore":\#(hasMore)}"#
        return try JSONDecoder().decode(CommandEventPage.self, from: Data(json.utf8))
    }

    func testRepeatedAndOverlappingPagesKeepEachStepOnce() throws {
        var timeline = CommandTimeline(taskID: "task_1")
        let first = try page([state(1, "exe_a", "queued", version: 1), state(2, "exe_a", "running", version: 2)], next: 2)
        XCTAssertTrue(timeline.apply(first))
        XCTAssertFalse(timeline.apply(first))
        let overlap = try page([state(2, "exe_a", "running", version: 2), state(5, "exe_a", "failed", version: 3, exitCode: 3)], next: 5)
        XCTAssertTrue(timeline.apply(overlap))
        XCTAssertEqual(timeline.events.map(\.cursor), [1, 2, 5])
        XCTAssertEqual(timeline.cursor, 5)
        XCTAssertFalse(timeline.apply(try page([state(1, "exe_a", "queued", version: 1)], next: 1)))
        XCTAssertEqual(timeline.cursor, 5)
        XCTAssertEqual(timeline.execution("exe_a")?.lifecycle, .failed)
        XCTAssertEqual(timeline.execution("exe_a")?.exitCode, 3)
    }

    func testUnknownEventKindsStayAsSteps() throws {
        let future = #"""
        {"cursor":9,"kind":"jev.decision","executionId":null,"parentExecutionId":null,"invocationId":null,
         "requestId":null,"commandId":null,"state":"selected","detail":{"choice":"a"},"traceId":null,
         "spanId":null,"createdAt":"2026-09-27T10:00:00Z"}
        """#
        var timeline = CommandTimeline(taskID: "task_1")
        XCTAssertTrue(timeline.apply(try page([future], next: 9)))
        XCTAssertEqual(timeline.events.first?.kind, .unknown("jev.decision"))
        XCTAssertEqual(timeline.events.first?.kind.label, "Jev decision")
    }

    func testStopAndCleanupStatesStayDistinct() {
        let cases: [(String, String?, String?, String?, ExecutionLifecycle)] = [
            ("running", nil, nil, nil, .running),
            ("running", nil, "2026-09-27T10:00:00Z", nil, .stopRequested),
            ("cancel_requested", nil, "2026-09-27T10:00:00Z", nil, .stopRequested),
            ("cancel_requested", "stopping", "2026-09-27T10:00:00Z", nil, .cleaningUp),
            ("cancelled", "confirmed_stopped", "2026-09-27T10:00:00Z", nil, .cancelled),
            ("cancelled", "unconfirmed", "2026-09-27T10:00:00Z", nil, .cleanupUnconfirmed),
            ("cancelled", nil, "2026-09-27T10:00:00Z", nil, .cleanupUnconfirmed),
            ("failed", "unconfirmed", nil, nil, .cleanupUnconfirmed),
            ("unknown", nil, nil, nil, .unknown),
            ("unknown", "unconfirmed", nil, nil, .unknown),
            ("failed", nil, nil, "abandoned_unknown", .reconciled("abandoned_unknown")),
            ("succeeded", "confirmed_stopped", nil, "confirmed_success", .reconciled("confirmed_success")),
            ("succeeded", "confirmed_stopped", nil, nil, .succeeded),
            ("expired", "confirmed_stopped", nil, nil, .expired),
            ("awaiting_approval", nil, nil, nil, .awaitingApproval),
            ("verifying", nil, nil, nil, .other("verifying")),
        ]
        for (state, cleanup, stop, outcome, expected) in cases {
            XCTAssertEqual(
                ExecutionLifecycle(state: state, cleanup: cleanup, stopRequestedAt: stop, outcome: outcome),
                expected,
                "\(state) \(cleanup ?? "-") \(stop ?? "-") \(outcome ?? "-")"
            )
        }
        XCTAssertNotEqual(ExecutionLifecycle.cleanupUnconfirmed.label, ExecutionLifecycle.cancelled.label)
        XCTAssertTrue(ExecutionLifecycle.cleanupUnconfirmed.mayStillAct)
        XCTAssertTrue(ExecutionLifecycle.unknown.mayStillAct)
        XCTAssertTrue(ExecutionLifecycle.cleaningUp.mayStillAct)
        XCTAssertFalse(ExecutionLifecycle.cancelled.mayStillAct)
        XCTAssertTrue(ExecutionLifecycle.reconciled("abandoned_unknown").isSettled)
    }

    func testSucceededScriptShowsItsFailedChildren() throws {
        var timeline = CommandTimeline(taskID: "task_1")
        _ = timeline.apply(try page([
            state(1, "exe_s", "running", version: 2, kind: "script"),
            call(2, script: "exe_s", sequence: 1, command: "exec.process", status: "pending"),
            state(3, "exe_p", "running", version: 2, parent: "exe_s"),
            call(4, script: "exe_s", sequence: 1, command: "exec.process", status: "accepted", child: "exe_p"),
            state(5, "exe_p", "failed", version: 3, parent: "exe_s", exitCode: 3),
            call(6, script: "exe_s", sequence: 2, command: "files.read", status: "pending"),
            call(7, script: "exe_s", sequence: 2, command: "files.read", status: "failed", errorCode: "not_found"),
            call(8, script: "exe_s", sequence: 3, command: "artifact.put", status: "succeeded"),
            state(9, "exe_s", "succeeded", version: 3, kind: "script"),
        ], next: 9))
        XCTAssertEqual(timeline.roots.map(\.id), ["exe_s"])
        let script = try XCTUnwrap(timeline.execution("exe_s"))
        XCTAssertEqual(script.lifecycle, .succeeded)
        XCTAssertEqual(script.calls.map(\.sequence), [1, 2, 3])
        XCTAssertEqual(timeline.failedChildren(of: "exe_s").map(\.sequence), [1, 2])
        XCTAssertEqual(timeline.failedChildren(of: "exe_s").last?.errorCode, "not_found")
        XCTAssertEqual(timeline.children(of: "exe_s").map(\.id), ["exe_p"])
        XCTAssertEqual(timeline.execution("exe_p")?.parentID, "exe_s")
    }

    func testOrphanChildrenStayVisibleAsRoots() throws {
        var timeline = CommandTimeline(taskID: "task_1")
        _ = timeline.apply(try page([state(4, "exe_p", "running", version: 2, parent: "exe_gone")], next: 4))
        XCTAssertEqual(timeline.roots.map(\.id), ["exe_p"])
    }

    func testRemainingWaitOnlyWhileUnsettled() throws {
        var timeline = CommandTimeline(taskID: "task_1")
        _ = timeline.apply(try page([
            state(1, "exe_a", "running", version: 2, deadlineAt: "2026-09-27T10:05:00Z"),
            state(2, "exe_b", "succeeded", version: 3, deadlineAt: "2026-09-27T10:05:00Z"),
            state(3, "exe_c", "running", version: 2, deadlineAt: "2026-09-27T09:00:00Z"),
        ], next: 3))
        let now = ISO8601DateFormatter().date(from: "2026-09-27T10:03:30Z")!
        XCTAssertEqual(timeline.execution("exe_a")?.remainingWait(now: now), 90)
        XCTAssertNil(timeline.execution("exe_b")?.remainingWait(now: now))
        XCTAssertEqual(timeline.execution("exe_c")?.remainingWait(now: now), 0)
    }

    func testReconciliationKeepsTheUnknownStep() throws {
        let reconciled = #"""
        {"cursor":4,"kind":"execution.reconciled","executionId":"exe_u","parentExecutionId":null,
         "invocationId":null,"requestId":"rec_1","commandId":null,"state":"failed",
         "detail":{"reconciliationId":"rec_1","disposition":"abandoned","outcome":"abandoned_unknown",
           "resolver":"operator","priorState":"unknown","resultingState":"failed"},
         "traceId":"trace_1","spanId":"exe_u","createdAt":"2026-09-27T10:00:04Z"}
        """#
        var timeline = CommandTimeline(taskID: "task_1")
        _ = timeline.apply(try page([
            state(1, "exe_u", "running", version: 2),
            state(2, "exe_u", "unknown", version: 3),
            state(3, "exe_u", "failed", version: 4, outcome: "abandoned_unknown"),
            reconciled,
        ], next: 4))
        let node = try XCTUnwrap(timeline.execution("exe_u"))
        XCTAssertEqual(node.lifecycle, .reconciled("abandoned_unknown"))
        XCTAssertEqual(timeline.history(of: "exe_u").map(\.state), ["running", "unknown", "failed", "failed"])
        XCTAssertEqual(timeline.history(of: "exe_u").last?.kind, .executionReconciled)
    }

    func testSocketParsesCommandEventNotification() {
        let frame = #"{"type":"command_event","task_id":"task_1","conversation_id":"conv_9","cursor":42}"#
        XCTAssertEqual(
            ChatSocket.parse(Data(frame.utf8), expectedConversationID: "desktop"),
            .commandEvent(taskId: "task_1", cursor: 42)
        )
        XCTAssertNil(ChatSocket.parse(Data(#"{"type":"command_event","cursor":1}"#.utf8)))
    }

    func testActivityDecodesTaskLinksWhenPresent() throws {
        let json = #"""
        [{"id":"run_1","conversationId":"c1","kind":"assistant","state":"completed","title":"t",
          "createdAt":"2026-09-27T10:00:00Z","completedAt":null,"taskId":"task_1","traceId":"trace_1",
          "executions":{"total":2,"running":0,"failed":1,"unknown":0,"cleanupUnconfirmed":0}},
         {"id":"run_2","conversationId":"c1","kind":"assistant","state":"failed","title":"u",
          "createdAt":"2026-09-27T10:00:00Z","completedAt":null}]
        """#
        let rows = try JSONDecoder().decode([ProjectActivity].self, from: Data(json.utf8))
        XCTAssertEqual(rows[0].taskId, "task_1")
        XCTAssertEqual(rows[0].traceId, "trace_1")
        XCTAssertEqual(rows[0].executions?.failed, 1)
        XCTAssertNil(rows[1].taskId)
        XCTAssertNil(rows[1].executions)
    }

    func testRecordedEffectsStayInspectablePerInvocation() throws {
        let effect = #"""
        {"cursor":3,"kind":"command.effect","executionId":null,"parentExecutionId":"exe_s",
         "invocationId":"inv_w","requestId":"exe_s:1","commandId":"files.write","state":"admitted",
         "detail":{"commandId":"files.write","effect":{"kind":"file_write","workspaceId":"ws_1",
           "path":"out/a.txt","oldDigest":null,"newDigest":"abc123"}},
         "traceId":"trace_1","spanId":"inv_w","createdAt":"2026-09-27T10:00:03Z"}
        """#
        var timeline = CommandTimeline(taskID: "task_1")
        _ = timeline.apply(try page([
            state(1, "exe_s", "running", version: 2, kind: "script"),
            call(2, script: "exe_s", sequence: 1, command: "files.write", status: "pending"),
            effect,
        ], next: 3))
        let recorded = try XCTUnwrap(timeline.effect(ofInvocation: "inv_w"))
        XCTAssertEqual(recorded.kind, "file_write")
        XCTAssertEqual(recorded.path, "out/a.txt")
        XCTAssertEqual(recorded.newDigest, "abc123")
        XCTAssertNil(recorded.oldDigest)
        XCTAssertEqual(timeline.events.first { $0.cursor == 3 }?.kind, .commandEffect)
        XCTAssertNil(timeline.effect(ofInvocation: "inv_other"))
    }

    func testCommandToolResultSummarizesWithoutRawJSON() throws {
        let accepted = #"{"status":"accepted","commandId":"exec.script","executionId":"exe_s","error":null,"trace":{"taskId":"task_1","runId":"r"}}"#
        let summary = try XCTUnwrap(CommandStepSummary(result: accepted))
        XCTAssertEqual(summary.commandId, "exec.script")
        XCTAssertEqual(summary.status, "accepted")
        XCTAssertEqual(summary.executionId, "exe_s")
        XCTAssertEqual(summary.taskId, "task_1")
        XCTAssertNil(summary.errorCode)
        let failed = #"{"status":"failed","commandId":"files.read","executionId":null,"error":{"code":"not_found","message":"m"},"trace":{"taskId":"task_1"}}"#
        XCTAssertEqual(CommandStepSummary(result: failed)?.errorCode, "not_found")
        XCTAssertNil(CommandStepSummary(result: "plain text"))
        XCTAssertNil(CommandStepSummary(result: #"{"status":"failed"}"#)?.taskId)
    }

    func testCommandSpanKindsDecode() {
        XCTAssertEqual(TraceSpanKind(rawValue: "command"), .command)
        XCTAssertEqual(TraceSpanKind(rawValue: "script"), .script)
        XCTAssertEqual(TraceSpanKind(rawValue: "process"), .process)
        XCTAssertEqual(TraceSpanKind.process.rawValue, "process")
    }
}
