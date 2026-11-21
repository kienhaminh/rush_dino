import Foundation
import XCTest
@testable import RushDinoCore

final class ChatTranscriptTests: XCTestCase {
    func testATurnKeepsItsProseAndCountsItsToolResults() throws {
        let json = #"""
        {"id":"desktop","messages":[
          {"id":"u1","role":"user","content":"news"},
          {"id":"a1","role":"assistant","content":"","tool_calls":[
            {"id":"c1","name":"web_search","arguments":{"query":"a"}},
            {"id":"c2","name":"web_search","arguments":{"query":"b"}}]},
          {"id":"c1","role":"tool","content":"{\"count\":1}"},
          {"id":"c2","role":"tool","content":"[tool_error:web_search] Rate limit"},
          {"id":"a2","role":"assistant","content":"done"},
          {"id":"u2","role":"user","content":"again"},
          {"id":"a3","role":"assistant","content":"  "}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        let agents = ChatTranscript.turns(detail.messages).compactMap { turn -> AgentTurn? in
            if case .agent(let agent) = turn { return agent }
            return nil
        }
        XCTAssertEqual(agents.map(\.messageIDs), [["a1", "c1", "c2", "a2"], ["a3"]])
        XCTAssertEqual(agents.map(\.stepCount), [2, 0])
        XCTAssertEqual(agents.map(\.text), ["done", ""])
    }
}
