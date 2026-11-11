import XCTest
@testable import RushDinoCore

final class ConversationEpochDecodingTests: XCTestCase {
    func testConversationDetailDecodesEpochFields() throws {
        let json = """
        {
          "id": "desktop",
          "messages": [],
          "epochId": "ep_test",
          "pendingChanges": true
        }
        """.data(using: .utf8)!
        let detail = try JSONDecoder().decode(ConversationDetail.self, from: json)
        XCTAssertEqual(detail.id, "desktop")
        XCTAssertEqual(detail.epochId, "ep_test")
        XCTAssertEqual(detail.pendingChanges, true)
    }

    func testRefreshConversationPromptResponseDecodes() throws {
        let json = """
        {"status": "refreshed", "epochId": "ep_new"}
        """.data(using: .utf8)!
        let response = try JSONDecoder().decode(RefreshConversationPromptResponse.self, from: json)
        XCTAssertEqual(response.status, "refreshed")
        XCTAssertEqual(response.epochId, "ep_new")
    }
}
