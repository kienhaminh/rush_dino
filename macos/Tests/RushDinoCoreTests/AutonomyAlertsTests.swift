import Foundation
import XCTest
@testable import RushDinoCore

// Ways the notification diff can fail:
// 1. The first poll after launch notifies about state that was already there.
// 2. An operator pause (no reason) notifies as if it were an auto-pause.
// 3. An item resumed and auto-paused again stays silent.
// 4. A failed fetch (missing section) makes the next poll re-notify old state.
// 5. Anything else notifies.
final class AutonomyAlertsTests: XCTestCase {
    func testADreamNotifiesOnceAboutItsProposals() {
        let quiet = DreamRun(id: "d0", status: "completed", approvals: 0, notifiedAt: nil)
        let asking = DreamRun(id: "d1", status: "completed", approvals: 3, notifiedAt: "t1")
        let before = AutonomySnapshot(agents: nil, dreams: [quiet])
        let after = AutonomySnapshot(agents: nil, dreams: [asking, quiet])
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: after), [.dreamApprovals(count: 3)])
        XCTAssertEqual(AutonomySnapshot.alerts(from: after, to: after), [])
    }

    func testFirstSnapshotIsABaseline() throws {
        let now = try snapshot(agentPausedAt: "t1")
        XCTAssertEqual(AutonomySnapshot.alerts(from: nil, to: now), [])
    }

    func testOperatorPauseDoesNotNotify() throws {
        let before = try snapshot()
        let after = try snapshot(agentOperatorPaused: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: after), [])
    }

    func testAutoPauseNotifiesPerPauseEvent() throws {
        let clear = try snapshot()
        let paused = try snapshot(agentPausedAt: "t1")
        let repaused = try snapshot(agentPausedAt: "t2")
        XCTAssertEqual(
            AutonomySnapshot.alerts(from: clear, to: paused),
            [.autoPaused(kind: .agent, name: "Coder")]
        )
        XCTAssertEqual(AutonomySnapshot.alerts(from: paused, to: paused), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: paused, to: repaused), [.autoPaused(kind: .agent, name: "Coder")])
    }

    func testFailedFetchCarriesThePreviousSectionForward() throws {
        let before = try snapshot(agentPausedAt: "t1")
        let partial = AutonomySnapshot(agents: nil)
            .merging(fallback: before)
        XCTAssertEqual(partial, before)
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: partial), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: partial, to: before), [])
    }

    func testSectionSeenForTheFirstTimeIsABaseline() throws {
        let noAgents = AutonomySnapshot(agents: nil)
        let withAgent = try snapshot(agentPausedAt: "t1")
        XCTAssertEqual(AutonomySnapshot.alerts(from: noAgents, to: withAgent), [])
    }

    // MARK: Fixtures

    private func snapshot(
        agentPausedAt: String? = nil,
        agentOperatorPaused: Bool = false
    ) throws -> AutonomySnapshot {
        let agentReason = agentPausedAt != nil
            ? #""auto_paused_failures""# : (agentOperatorPaused ? #""agent_paused""# : "null")
        let agent = """
        {"id":"coder","name":"Coder","emoji":"🤖","workspace":"/w","description":"",
         "inboxEnabled":false,"dataCapable":false,"consecutiveFailures":0,"failingRunIds":[],
         "pausedReason":\(agentReason),"pausedAt":\(agentPausedAt.map { "\"\($0)\"" } ?? "null")}
        """
        return AutonomySnapshot(
            agents: [try decode(AgentSummary.self, agent)]
        )
    }

    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
