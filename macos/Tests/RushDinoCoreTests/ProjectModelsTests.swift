import Foundation
import XCTest
@testable import RushDinoCore

final class ProjectModelsTests: XCTestCase {
    func testProjectSummaryAndDetailDecodeTypedFields() throws {
        let json = #"""
        {
            "items": [
                {
                    "id": "proj_12345",
                    "name": "RushDino Mobile",
                    "description": "iOS and macOS desktop application",
                    "path": "/Users/user/Code/mobile",
                    "planCount": 3,
                    "createdAt": "2026-09-26T00:00:00Z",
                    "updatedAt": "2026-09-26T01:00:00Z"
                }
            ]
        }
        """#

        let response = try JSONDecoder().decode(ProjectListResponse.self, from: Data(json.utf8))
        XCTAssertEqual(response.items.count, 1)
        let item = response.items[0]
        XCTAssertEqual(item.id, "proj_12345")
        XCTAssertEqual(item.name, "RushDino Mobile")
        XCTAssertEqual(item.description, "iOS and macOS desktop application")
        XCTAssertEqual(item.path, "/Users/user/Code/mobile")
        XCTAssertEqual(item.planCount, 3)
    }

    func testProjectDetailWithPlansDecode() throws {
        let json = #"""
        {
            "project": {
                "id": "proj_abc",
                "name": "E-Commerce",
                "description": "Storefront API",
                "path": "/repo",
                "planCount": 1,
                "createdAt": "2026-09-26T00:00:00Z",
                "updatedAt": "2026-09-26T01:00:00Z"
            },
            "plans": [
                {
                    "planId": "work_1",
                    "objective": "Build and release",
                    "state": "executing",
                    "reason": "Running node",
                    "planVersion": 2,
                    "revisionId": "rev_1",
                    "conversationId": "desktop",
                    "createdAt": "2026-09-26T00:00:00Z",
                    "updatedAt": "2026-09-26T00:05:00Z"
                }
            ]
        }
        """#

        let detail = try JSONDecoder().decode(ProjectDetail.self, from: Data(json.utf8))
        XCTAssertEqual(detail.id, "proj_abc")
        XCTAssertEqual(detail.project.name, "E-Commerce")
        XCTAssertEqual(detail.plans.count, 1)
        XCTAssertEqual(detail.plans[0].planId, "work_1")
        XCTAssertEqual(detail.plans[0].objective, "Build and release")
    }

    func testCreateAndUpdateProjectRequestsEncode() throws {
        let create = CreateProjectRequest(name: "New Project", description: "Desc", path: "/path")
        let data = try JSONEncoder().encode(create)
        let dict = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        XCTAssertEqual(dict?["name"] as? String, "New Project")
        XCTAssertEqual(dict?["description"] as? String, "Desc")
        XCTAssertEqual(dict?["path"] as? String, "/path")
    }
}
