import Foundation
import XCTest
@testable import RushDinoCore

final class AgentModelsTests: XCTestCase {
    func testAgentAssignmentsDecodeWithLegacyCompatibility() throws {
        let json = #"""
        {
          "id":"pm","name":"PM","emoji":"🦖","workspace":"/agents/pm.md",
          "description":"Manages each project","inboxEnabled":true,"dataCapable":false,
          "projectId":null,"projectName":null,"teamRole":"pm","managerAgentId":null,
          "projectAssignments":[
            {"projectId":"proj_a","projectName":"Alpha","role":"pm","managerAgentId":null,"sessionId":"pm-alpha"},
            {"projectId":"proj_b","projectName":"Beta","role":"pm","managerAgentId":null,"sessionId":"pm-beta"}
          ]
        }
        """#

        let agent = try JSONDecoder().decode(AgentSummary.self, from: Data(json.utf8))
        XCTAssertNil(agent.projectID)
        XCTAssertNil(agent.projectName)
        XCTAssertEqual(agent.projectAssignments.map(\.projectID), ["proj_a", "proj_b"])
        XCTAssertEqual(agent.projectAssignments.map(\.sessionID), ["pm-alpha", "pm-beta"])
        XCTAssertEqual(agent.projectAssignmentSummary, "Assigned to 2 Projects · Alpha, Beta")
        var legacy = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        legacy.removeValue(forKey: "projectAssignments")
        let legacyAgent = try JSONDecoder().decode(
            AgentSummary.self, from: JSONSerialization.data(withJSONObject: legacy)
        )
        XCTAssertTrue(legacyAgent.projectAssignments.isEmpty)
        XCTAssertNil(legacyAgent.projectAssignmentSummary)
    }
}
