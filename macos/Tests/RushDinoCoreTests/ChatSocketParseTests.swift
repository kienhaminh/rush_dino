import Foundation
import XCTest
@testable import RushDinoCore

final class ChatSocketParseTests: XCTestCase {
    private func parse(_ json: String, expectedConversationID: String? = nil) -> ChatSocketEvent? {
        ChatSocket.parse(Data(json.utf8), expectedConversationID: expectedConversationID)
    }

    func testStreamingFrames() {
        XCTAssertEqual(
            parse(#"{"type":"run_accepted","run_id":"r1","conversation_id":"main"}"#),
            .runAccepted(runId: "r1")
        )
        XCTAssertEqual(
            parse(#"{"type":"chat_chunk","delta":"hi","run_id":"r1","conversation_id":"main"}"#),
            .chunk(delta: "hi", runId: "r1")
        )
        XCTAssertEqual(
            parse(#"{"type":"assistant_message","content":"done"}"#),
            .completed(content: "done", runId: nil)
        )
        XCTAssertEqual(
            parse(#"{"type":"user_message","channel":"telegram","content":"hey","conversation_id":"main"}"#),
            .remoteUserMessage(channel: "telegram", content: "hey")
        )
        XCTAssertEqual(parse(#"{"type":"session_reset"}"#), .sessionReset)
        XCTAssertEqual(parse(#"{"type":"tool_end","tool_name":"shell"}"#), .tool(name: "shell", completed: true))
        XCTAssertEqual(parse(#"{"type":"error","message":"boom"}"#), .failure("boom"))
        XCTAssertNil(parse(#"{"type":"unknown"}"#))
    }

    func testApprovalRequest() {
        let event = parse(#"{"type":"approval_request","request_id":"r1","tool":"shell","args":{"cmd":"ls"}}"#)
        XCTAssertEqual(
            event,
            .approval(PendingApproval(requestId: "r1", tool: "shell", arguments: .object(["cmd": .string("ls")])))
        )
    }

    func testInputRequestUsesCamelCaseSpec() {
        let json = #"""
        {"type":"input_request","request_id":"q1","conversation_id":"c1","created_at":"now",
         "payload":{"spec":{"kind":"form","title":"Key?","submitLabel":"Save",
           "fields":[{"name":"token","label":"Token","type":"text","required":true,"secret":true},
                     {"name":"env","label":"Env","type":"select","options":[{"label":"Prod","value":"prod"}]}]}}}
        """#
        guard case .inputRequest(let request)? = parse(json) else {
            return XCTFail("expected input request")
        }
        XCTAssertEqual(request.requestId, "q1")
        XCTAssertEqual(request.spec.submitLabel, "Save")
        XCTAssertEqual(request.spec.fields.map(\.name), ["token", "env"])
        XCTAssertTrue(request.spec.fields[0].secret)
        XCTAssertEqual(request.spec.fields[1].options.first?.value, "prod")
    }

    func testConversationActivityContainsMetadataOnlyAndOtherConversationFramesAreDropped() {
        let activity = #"{"type":"conversation_activity","conversation_id":"telegram-1","source":"telegram","activity":"user_message"}"#
        XCTAssertEqual(
            parse(activity, expectedConversationID: "desktop"),
            .conversationActivity(conversationID: "telegram-1", source: "telegram", activity: "user_message")
        )
        XCTAssertNil(parse(
            #"{"type":"assistant_message","conversation_id":"telegram-1","content":"private"}"#,
            expectedConversationID: "desktop"
        ))
        XCTAssertEqual(
            parse(
                #"{"type":"conversation_activity","conversation_id":"telegram-1","source":"telegram","activity":"user_message","content":"private"}"#,
                expectedConversationID: "desktop"
            ),
            .conversationActivity(conversationID: "telegram-1", source: "telegram", activity: "user_message")
        )
    }

    func testConversationDetailDecodesCamelCasePendingInputRequests() throws {
        let json = #"""
        {"id":"main","messages":[],
         "pendingInputRequests":[{"requestId":"q2","conversationId":"main","sessionId":"s",
           "createdAt":"now","payload":{"spec":{"kind":"question","title":"Name?","fields":[]}}}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        XCTAssertEqual(detail.pendingInputRequests?.map(\.requestId), ["q2"])
        XCTAssertEqual(detail.pendingInputRequests?.first?.conversationId, "main")
    }
}
