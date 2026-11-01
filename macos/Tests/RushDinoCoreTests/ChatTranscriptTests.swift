import Foundation
import XCTest
@testable import RushDinoCore

final class ChatTranscriptTests: XCTestCase {
    func testHistoryToolErrorsStayFailed() throws {
        let json = #"""
        {"id":"desktop","messages":[
          {"id":"u1","role":"user","content":"news"},
          {"id":"a1","role":"assistant","content":"","tool_calls":[
            {"id":"c1","name":"web_search","arguments":{"query":"a"}},
            {"id":"c2","name":"web_search","arguments":{"query":"b"}}]},
          {"id":"c1","role":"tool","content":"{\"count\":1}"},
          {"id":"c2","role":"tool","content":"[tool_error:web_search] Rate limit: web_search has been called 1 time(s)"},
          {"id":"a2","role":"assistant","content":"done"}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        guard case .agent(let turn)? = ChatTranscript.turns(detail.messages).last else { return XCTFail("no agent turn") }
        XCTAssertEqual(turn.steps.map(\.name), ["web_search", "web_search"])
        XCTAssertEqual(turn.steps.map(\.state), [.done, .failed])
    }

    func testToolOutputMentioningAnErrorIsNotFailed() {
        let messages = [
            ChatMessage(role: .user, content: "grep"),
            ChatMessage(role: .tool, content: "found: [tool_error:x] inside a file", id: "t1"),
        ]
        guard case .agent(let turn)? = ChatTranscript.turns(messages).last else { return XCTFail("no agent turn") }
        XCTAssertEqual(turn.steps.map(\.state), [.done])
    }

    func testATurnWorkedFromTheQuestionToItsLastReply() {
        let messages = [
            ChatMessage(role: .user, content: "check", id: "u1", createdAt: "2026-10-21T10:00:00Z"),
            ChatMessage(role: .assistant, content: "Looking.", id: "a1", createdAt: "2026-10-21T10:00:02Z"),
            ChatMessage(role: .assistant, content: "Done.", id: "a2", createdAt: "2026-10-21T10:00:08.5Z"),
            ChatMessage(role: .user, content: "again", id: "u2"),
            ChatMessage(role: .assistant, content: "Sure.", id: "a3", createdAt: "2026-10-21T10:01:00Z"),
        ]
        let worked = ChatTranscript.workDurations(ChatTranscript.turns(messages))
        XCTAssertEqual(worked["a1"], 8.5)
        XCTAssertNil(worked["a3"], "no start time, no duration")
        XCTAssertEqual(ChatTranscript.workedLabel(8.5), "8s")
        XCTAssertEqual(ChatTranscript.workedLabel(65), "65s")
    }
}
