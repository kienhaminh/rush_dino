// Historical Project transcripts and Main request context. Failure modes:
// 1. a bound conversation decodes without its project and looks unbound;
// 2. an unbound or pre-binding conversation fails to decode;
// 3. project detail from a server without conversations/activity fails;
// 4. activity loses its conversation or state;
// 5. a Main chat frame loses the explicit Project of a Project request.
import Foundation
import XCTest
@testable import RushDinoCore

final class ProjectConversationTests: XCTestCase {
    func testConversationKeepsItsProjectBinding() throws {
        let json = #"""
        {"items": [
            {"id": "c1", "title": "Alpha work", "source": "desktop", "kind": "user", "ownerId": "local", "projectId": "proj_a"},
            {"id": "desktop", "title": "Desktop", "source": "desktop", "kind": "user", "projectId": null},
            {"id": "legacy", "title": "Legacy", "source": "desktop", "kind": "user"}
        ]}
        """#
        let items = try JSONDecoder().decode(ConversationListResponse.self, from: Data(json.utf8)).items
        XCTAssertEqual(items.map(\.projectID), ["proj_a", nil, nil])
    }

    func testProjectDetailDecodesConversationsAndActivity() throws {
        let json = #"""
        {
            "project": {"id": "proj_a", "name": "Alpha", "description": "", "path": "", "planCount": 0,
                        "createdAt": "2026-09-27T00:00:00Z", "updatedAt": "2026-09-27T00:00:00Z"},
            "plans": [],
            "conversations": [{"id": "c1", "title": "Alpha work", "source": "desktop", "kind": "user", "projectId": "proj_a"}],
            "activity": [{"id": "run_1", "conversationId": "c1", "kind": "assistant", "state": "completed",
                          "title": "hello", "createdAt": "2026-09-27T00:01:00Z", "completedAt": null}]
        }
        """#
        let detail = try JSONDecoder().decode(ProjectDetail.self, from: Data(json.utf8))
        XCTAssertEqual(detail.conversations.map(\.id), ["c1"])
        XCTAssertEqual(detail.activity.count, 1)
        XCTAssertEqual(detail.activity[0].conversationId, "c1")
        XCTAssertEqual(detail.activity[0].state, "completed")
        XCTAssertTrue(detail.plans.isEmpty)
    }

    func testProjectDetailWithoutBindingFieldsStillDecodes() throws {
        let json = #"""
        {"project": {"id": "proj_a", "name": "Alpha", "description": "", "path": "", "planCount": 0,
                     "createdAt": "2026-09-27T00:00:00Z", "updatedAt": "2026-09-27T00:00:00Z"},
         "plans": []}
        """#
        let detail = try JSONDecoder().decode(ProjectDetail.self, from: Data(json.utf8))
        XCTAssertTrue(detail.conversations.isEmpty)
        XCTAssertTrue(detail.activity.isEmpty)
    }

    func testChatFrameCarriesTheBoundProjectOnly() {
        let bound = ChatSocket.chatFrame("hi", thinkingMode: "medium", projectID: "proj_a")
        XCTAssertEqual(bound["project_id"], .string("proj_a"))
        XCTAssertEqual(bound["message"], .string("hi"))
        let unbound = ChatSocket.chatFrame("hi", thinkingMode: "medium", projectID: nil)
        XCTAssertNil(unbound["project_id"])
    }
}
