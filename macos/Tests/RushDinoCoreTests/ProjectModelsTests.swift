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
                    "workflowCount": 3,
                    "pmAgentId": "rex",
                    "pmSessionId": "pm-session-a",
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
        XCTAssertEqual(item.workflowCount, 3)
        XCTAssertEqual(item.pmAgentId, "rex")
        XCTAssertEqual(item.pmSessionId, "pm-session-a")
    }

    func testProjectDetailWithWorkflowsDecode() throws {
        let json = #"""
        {
            "project": {
                "id": "proj_abc",
                "name": "E-Commerce",
                "description": "Storefront API",
                "path": "/repo",
                "workflowCount": 1,
                "createdAt": "2026-09-26T00:00:00Z",
                "updatedAt": "2026-09-26T01:00:00Z"
            },
            "workflows": [
                {
                    "workflowId": "work_1",
                    "objective": "Build and release",
                    "state": "executing",
                    "reason": "Running node",
                    "workflowVersion": 2,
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
        XCTAssertEqual(detail.workflows.count, 1)
        XCTAssertEqual(detail.workflows[0].workflowId, "work_1")
        XCTAssertEqual(detail.workflows[0].objective, "Build and release")
    }

    func testCreateAndUpdateProjectRequestsEncode() throws {
        let create = CreateProjectRequest(name: "New Project", description: "Desc", path: "/path")
        let data = try JSONEncoder().encode(create)
        let dict = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        XCTAssertEqual(dict?["name"] as? String, "New Project")
        XCTAssertEqual(dict?["description"] as? String, "Desc")
        XCTAssertEqual(dict?["path"] as? String, "/path")
    }

    func testBackgroundRunIsGeneratingSpecs() throws {
        let json = #"""
        {
            "id": "run_1",
            "kind": "background",
            "state": "running",
            "title": "Generate Specs · Mobile App",
            "inputText": "[Mobile App](rushdino://projects/proj_123)\n\nGenerate Specs with the spec-bootstrap skill.",
            "createdAt": "2026-10-06T00:00:00Z",
            "updatedAt": "2026-10-06T00:00:01Z"
        }
        """#
        let run = try JSONDecoder().decode(BackgroundRun.self, from: Data(json.utf8))
        XCTAssertTrue(run.isActive)
        XCTAssertTrue(run.isGeneratingSpecs)
        XCTAssertTrue(run.targetsProject(id: "proj_123", name: "Mobile App"))
        XCTAssertFalse(run.targetsProject(id: "proj_999", name: "Other"))

        let completedJson = #"""
        {
            "id": "run_2",
            "kind": "background",
            "state": "completed",
            "title": "Generate Specs · Mobile App",
            "inputText": "[Mobile App](rushdino://projects/proj_123)\n\nGenerate Specs with the spec-bootstrap skill.",
            "createdAt": "2026-10-06T00:00:00Z",
            "updatedAt": "2026-10-06T00:01:00Z"
        }
        """#
        let completedRun = try JSONDecoder().decode(BackgroundRun.self, from: Data(completedJson.utf8))
        XCTAssertFalse(completedRun.isActive)
        XCTAssertFalse(completedRun.isGeneratingSpecs)
    }

    func testProjectActivityIsGeneratingSpecs() throws {
        let json = #"""
        {
            "id": "run_act",
            "conversationId": "conv_1",
            "kind": "background",
            "state": "running",
            "title": "Generate Specs · Mobile App",
            "createdAt": "2026-10-06T00:00:00Z"
        }
        """#
        let act = try JSONDecoder().decode(ProjectActivity.self, from: Data(json.utf8))
        XCTAssertTrue(act.isActive)
        XCTAssertTrue(act.isGeneratingSpecs)

        let completedJson = #"""
        {
            "id": "run_act2",
            "conversationId": "conv_1",
            "kind": "background",
            "state": "completed",
            "title": "Generate Specs · Mobile App",
            "createdAt": "2026-10-06T00:00:00Z",
            "completedAt": "2026-10-06T00:02:00Z"
        }
        """#
        let completedAct = try JSONDecoder().decode(ProjectActivity.self, from: Data(completedJson.utf8))
        XCTAssertFalse(completedAct.isActive)
        XCTAssertFalse(completedAct.isGeneratingSpecs)
    }

    func testBackgroundRunDecodesParentLineage() throws {
        let json = #"""
        {
            "id": "child_run_1",
            "kind": "assistant",
            "state": "running",
            "title": "researcher: Market analysis",
            "inputText": "Analyze competitors",
            "sessionId": "researcher-task",
            "parentSessionId": "desktop",
            "parentRunId": "parent_run_1",
            "parentTitle": "Desktop Chat",
            "source": "tool:delegate",
            "createdAt": "2026-10-06T00:00:00Z",
            "updatedAt": "2026-10-06T00:00:01Z"
        }
        """#
        let run = try JSONDecoder().decode(BackgroundRun.self, from: Data(json.utf8))
        XCTAssertEqual(run.id, "child_run_1")
        XCTAssertEqual(run.parentSessionId, "desktop")
        XCTAssertEqual(run.parentRunId, "parent_run_1")
        XCTAssertEqual(run.parentTitle, "Desktop Chat")
        XCTAssertEqual(run.source, "tool:delegate")
    }
}
