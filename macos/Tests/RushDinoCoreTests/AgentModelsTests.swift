import Foundation
import XCTest
@testable import RushDinoCore

final class AgentModelsTests: XCTestCase {
    func testAgentTeamFieldsDecode() throws {
        let json = #"""
        {
          "id":"pm","name":"PM","emoji":"🦖","workspace":"/agents/pm.md",
          "description":"Manages work","inboxEnabled":true,"dataCapable":false,
          "teamRole":"pm","managerAgentId":"boss"
        }
        """#

        let agent = try JSONDecoder().decode(AgentSummary.self, from: Data(json.utf8))
        XCTAssertEqual(agent.teamRole, "pm")
        XCTAssertEqual(agent.managerAgentID, "boss")
    }
}
