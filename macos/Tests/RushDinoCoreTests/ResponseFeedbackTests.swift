import Foundation
import XCTest
@testable import RushDinoCore

/// Failure modes: a turn's reply id points at a tool-calling or unsaved message, so the server
/// refuses the seen report or rates the wrong response; a blank correction is sent as one; an
/// empty rating with no correction is sent at all.
final class ResponseFeedbackTests: XCTestCase {
    func testTheReplyIsTheLastSavedTextWithoutToolCalls() throws {
        let json = #"""
        {"id":"desktop","messages":[
          {"id":"u1","role":"user","content":"news"},
          {"id":"a1","role":"assistant","content":"Checking.","tool_calls":[
            {"id":"c1","name":"web_search","arguments":{"query":"a"}}]},
          {"id":"c1","role":"tool","content":"{\"count\":1}"},
          {"id":"a2","role":"assistant","content":"Here is the news."}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        guard case .agent(let turn)? = ChatTranscript.turns(detail.messages).last else { return XCTFail("no agent turn") }
        XCTAssertEqual(turn.replyMessageID, "a2")
    }

    func testATurnThatOnlyCalledToolsHasNoReply() throws {
        let json = #"""
        {"id":"desktop","messages":[
          {"id":"u1","role":"user","content":"news"},
          {"id":"a1","role":"assistant","content":"Checking.","tool_calls":[
            {"id":"c1","name":"web_search","arguments":{"query":"a"}}]},
          {"id":"c1","role":"tool","content":"{\"count\":1}"}]}
        """#
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: Data(json.utf8))
        guard case .agent(let turn)? = ChatTranscript.turns(detail.messages).last else { return XCTFail("no agent turn") }
        XCTAssertNil(turn.replyMessageID)
    }

    func testAStreamedReplyWithoutAServerIDHasNoReply() {
        let messages = [
            ChatMessage(role: .user, content: "hi", id: "u1"),
            ChatMessage(role: .assistant, content: "Hello.", id: ""),
        ]
        guard case .agent(let turn)? = ChatTranscript.turns(messages).last else { return XCTFail("no agent turn") }
        XCTAssertNil(turn.replyMessageID)
    }

    func testFeedbackSendsTheRatingAndATrimmedCorrection() throws {
        let feedback = try XCTUnwrap(ResponseFeedback(rating: .down, correction: "  Use tabs.\n"))
        let body = try JSONSerialization.jsonObject(with: JSONEncoder().encode(feedback)) as? [String: String]
        XCTAssertEqual(body, ["rating": "down", "correction": "Use tabs."])
    }

    func testABlankCorrectionIsLeftOut() throws {
        let feedback = try XCTUnwrap(ResponseFeedback(rating: .up, correction: "   "))
        let body = try JSONSerialization.jsonObject(with: JSONEncoder().encode(feedback)) as? [String: String]
        XCTAssertEqual(body, ["rating": "up"])
    }

    func testNothingToSendIsNoFeedback() {
        XCTAssertNil(ResponseFeedback(rating: nil, correction: " "))
    }

    /// The server counts Unicode scalars and refuses more than 4000 after trimming.
    func testACorrectionOverTheServerLimitIsRefusedBeforeSending() {
        XCTAssertNil(ResponseFeedback.correctionProblem(String(repeating: "x", count: 4000)))
        XCTAssertNil(ResponseFeedback.correctionProblem("  " + String(repeating: "x", count: 4000) + "\n"))
        XCTAssertNotNil(ResponseFeedback.correctionProblem(String(repeating: "x", count: 4001)))
        // 2001 characters, 4002 scalars.
        XCTAssertNotNil(ResponseFeedback.correctionProblem(String(repeating: "👍🏽", count: 2001)))
    }
}
