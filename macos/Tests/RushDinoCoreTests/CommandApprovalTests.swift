import Foundation
import XCTest
@testable import RushDinoCore

final class CommandApprovalTests: XCTestCase {
    private let operation = #"""
    {"approvalId":"apr_1","kind":"operation","state":"pending","version":3,
     "taskId":"task_1","projectId":"proj_1","conversationId":"conv_1",
     "commandId":"exec.process","contractVersion":1,"requestId":"r1",
     "effects":["process_execution","project_modification"],
     "resources":[{"resource":"workspace","workspaceId":"fld_1","path":"/work/app"}],
     "arguments":{"workspaceId":"fld_1","argv":["/bin/sh","-c","make test"],"mode":"oneshot"},
     "capabilitiesDelta":[],"reason":null,"grantVersion":1,
     "expiresAt":"2026-09-27T01:46:13.243Z","createdAt":"2026-09-27T01:31:13.243Z",
     "decision":null,"outcome":null}
    """#

    private let scope = #"""
    {"approvalId":"apr_2","kind":"scope","state":"pending","version":1,
     "taskId":"task_1","projectId":"proj_1","conversationId":"conv_1",
     "commandId":"approval.request","contractVersion":1,"requestId":"r2",
     "effects":[],"resources":[{"resource":"grant","taskId":"task_1","capabilities":["files.write"]}],
     "arguments":null,"capabilitiesDelta":["files.write"],"reason":"apply the fix",
     "grantVersion":1,"expiresAt":"2026-09-27T01:46:13Z","createdAt":"2026-09-27T01:31:13Z",
     "decision":null,"outcome":null}
    """#

    private func decode(_ json: String) throws -> CommandApproval {
        try JSONDecoder().decode(CommandApproval.self, from: Data(json.utf8))
    }

    func testOperationShowsEffectsResourcesArgvAndExpiry() throws {
        let approval = try decode(operation)
        XCTAssertEqual(approval.id, "apr_1")
        XCTAssertEqual(approval.title, "exec.process")
        XCTAssertEqual(approval.effectLabels, ["Runs processes", "Modifies project files"])
        XCTAssertEqual(approval.resourceLines, ["Workspace /work/app"])
        XCTAssertEqual(approval.commandLine, "/bin/sh -c make test")
        XCTAssertEqual(
            approval.expiresAt,
            ISO8601DateFormatter.fractional.date(from: "2026-09-27T01:46:13.243Z")
        )
    }

    func testScopeShowsDeltaAndReason() throws {
        let approval = try decode(scope)
        XCTAssertEqual(approval.title, "Grant files.write")
        XCTAssertEqual(approval.resourceLines, ["Adds files.write to the task grant"])
        XCTAssertNil(approval.commandLine)
        XCTAssertEqual(approval.reason, "apply the fix")
        XCTAssertNotNil(approval.expiresAt)
    }

    func testResolveEnvelopePinsTheDisplayedVersion() throws {
        let approval = try decode(operation)
        let envelope = approval.resolveEnvelope(requestID: "req-1", approved: false)
        XCTAssertEqual(envelope["commandId"]?.stringValue, "approval.resolve")
        XCTAssertEqual(envelope["requestId"]?.stringValue, "req-1")
        XCTAssertEqual(envelope["arguments"]?["approvalId"]?.stringValue, "apr_1")
        XCTAssertEqual(envelope["arguments"]?["expectedVersion"], .number(3))
        XCTAssertEqual(envelope["arguments"]?["decision"]?.stringValue, "deny")
        XCTAssertEqual(
            approval.resolveEnvelope(requestID: "req-2", approved: true)["arguments"]?["decision"]?.stringValue,
            "approve"
        )
    }

    func testListDecodesServerQueue() throws {
        let list = try JSONDecoder().decode([CommandApproval].self, from: Data("[\(operation),\(scope)]".utf8))
        XCTAssertEqual(list.map(\.id), ["apr_1", "apr_2"])
    }

    func testSocketFrameIsANotificationOnly() {
        let frame = #"{"type":"command_approval","approval_id":"apr_1","task_id":"task_1","state":"released","version":2}"#
        XCTAssertEqual(
            ChatSocket.parse(Data(frame.utf8), expectedConversationID: "desktop"),
            .commandApprovalChanged(approvalId: "apr_1")
        )
    }
}
