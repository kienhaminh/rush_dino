import Foundation
import XCTest
@testable import RushDinoCore

final class ChatSocketParseTests: XCTestCase {
    private func parse(_ json: String) -> ChatSocketEvent? {
        ChatSocket.parse(Data(json.utf8))
    }

    func testStreamingFrames() {
        XCTAssertEqual(
            parse(#"{"type":"chat_chunk","delta":"hi","conversation_id":"c1"}"#),
            .chunk(delta: "hi", conversationId: "c1")
        )
        XCTAssertEqual(
            parse(#"{"type":"assistant_message","content":"done"}"#),
            .completed(content: "done", conversationId: nil)
        )
        XCTAssertEqual(parse(#"{"type":"session_reset"}"#), .reset)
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
}
