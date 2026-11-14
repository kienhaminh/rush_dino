import Foundation
import XCTest
import RushDinoCore

final class InputRequestTests: XCTestCase {
    func testVersionedFormAndApprovalDecodeFromConversationState() throws {
        let json = #"""
        {"id":"main","messages":[],"pendingInputRequests":[{"requestId":"form-v1","conversationId":"main","payload":{
          "approval":{"command":"pwd","cwd":"/test"},"spec":{
          "kind":"form","version":1,"columns":2,"title":"Project setup","submitLabel":"Save",
          "sections":[{"id":"scope","title":"Scope"}],
          "fields":[{"name":"mode","label":"Mode","type":"radio","section":"scope","options":[{"label":"Module","value":"module"}]},
                    {"name":"due","label":"Due","type":"date","required":true,"visibleWhen":{"field":"mode","equals":"module"}},
                    {"name":"confirm","label":"Confirm","type":"checkbox"}]}}}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        let request = try XCTUnwrap(detail.pendingInputRequests?.first)
        let spec = request.spec
        XCTAssertEqual(request.requestId, "form-v1")
        XCTAssertEqual(request.conversationId, "main")
        XCTAssertEqual(request.approvalCommand, "pwd")
        XCTAssertEqual(spec.version, 1)
        XCTAssertEqual(spec.columns, 2)
        XCTAssertEqual(spec.submitLabel, "Save")
        XCTAssertEqual(spec.sections.first?.title, "Scope")
        XCTAssertEqual(spec.fields.map(\.type), [.radio, .date, .checkbox])
        XCTAssertEqual(spec.fields.first?.options.first?.value, "module")
        XCTAssertEqual(spec.fields[1].visibleWhen?.field, "mode")
        XCTAssertEqual(spec.fields[1].visibleWhen?.equals, .string("module"))
    }
}
