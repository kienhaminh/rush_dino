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
        guard case .completed(let message, let runID)? = parse(#"{"type":"assistant_message","content":"done"}"#) else {
            return XCTFail("expected an assistant completion")
        }
        XCTAssertEqual(message?.content, "done")
        XCTAssertEqual(message?.role, .assistant)
        XCTAssertTrue(message?.id.isEmpty == true)
        XCTAssertNil(runID)
        XCTAssertEqual(
            parse(#"{"type":"tool_end","tool_name":"shell","tool_call_id":"c1","result":"ok","run_id":"r1"}"#),
            .tool(ToolStep(id: "c1", name: "shell", result: "ok", state: .done), runId: "r1")
        )
        XCTAssertEqual(parse(#"{"type":"error","message":"boom"}"#), .failure("boom"))
        XCTAssertNil(parse(#"{"type":"unknown"}"#))
    }

    func testInputRequestUsesCamelCaseSpec() {
        let json = #"""
        {"type":"input_request","request_id":"q1","conversation_id":"c1","created_at":"now",
         "payload":{"spec":{"kind":"form","title":"Key?","submitLabel":"Save",
           "fields":[{"name":"token","label":"Token","type":"text","required":true},
                     {"name":"env","label":"Env","type":"select","options":[{"label":"Prod","value":"prod"}]}]}}}
        """#
        guard case .inputRequest(let request)? = parse(json) else {
            return XCTFail("expected input request")
        }
        XCTAssertEqual(request.requestId, "q1")
        XCTAssertEqual(request.spec.submitLabel, "Save")
        XCTAssertEqual(request.spec.fields.map(\.name), ["token", "env"])
        XCTAssertEqual(request.spec.fields[1].options.first?.value, "prod")
    }

    func testVersionedFormDecodesNewControlsAndConditions() throws {
        let json = #"""
        {"id":"main","messages":[],"pendingInputRequests":[{"requestId":"form-v1","payload":{"spec":{
          "kind":"form","version":1,"columns":2,"title":"Project setup",
          "sections":[{"id":"scope","title":"Scope"}],
          "fields":[{"name":"mode","label":"Mode","type":"radio","section":"scope","options":[{"label":"Module","value":"module"}]},
                    {"name":"due","label":"Due","type":"date","required":true,"visibleWhen":{"field":"mode","equals":"module"}},
                    {"name":"confirm","label":"Confirm","type":"checkbox"}]}}}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        let spec = try XCTUnwrap(detail.pendingInputRequests?.first?.spec)
        XCTAssertEqual(spec.version, 1)
        XCTAssertEqual(spec.columns, 2)
        XCTAssertEqual(spec.sections.first?.title, "Scope")
        XCTAssertEqual(spec.fields.map(\.type), [.radio, .date, .checkbox])
        XCTAssertEqual(spec.fields[1].visibleWhen?.field, "mode")
        XCTAssertEqual(spec.fields[1].visibleWhen?.equals, .string("module"))
    }

    func testConversationActivityContainsMetadataOnlyAndOtherConversationFramesAreDropped() {
        let activity = #"{"type":"conversation_activity","conversation_id":"desktop-2","source":"desktop","activity":"user_message"}"#
        XCTAssertEqual(
            parse(activity, expectedConversationID: "desktop"),
            .conversationActivity(conversationID: "desktop-2", source: "desktop", activity: "user_message")
        )
        XCTAssertNil(parse(
            #"{"type":"assistant_message","conversation_id":"desktop-2","content":"private"}"#,
            expectedConversationID: "desktop"
        ))
        XCTAssertEqual(
            parse(
                #"{"type":"conversation_activity","conversation_id":"desktop-2","source":"desktop","activity":"user_message","content":"private"}"#,
                expectedConversationID: "desktop"
            ),
            .conversationActivity(conversationID: "desktop-2", source: "desktop", activity: "user_message")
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
