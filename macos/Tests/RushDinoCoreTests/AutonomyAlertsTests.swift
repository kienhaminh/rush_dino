import Foundation
import XCTest
@testable import RushDinoCore

// Ways the notification diff can fail:
// 1. The first poll after launch notifies about state that was already there.
// 2. A kill switch that did not change notifies on every poll.
// 3. An operator pause (no reason) notifies as if it were an auto-pause.
// 4. An item resumed and auto-paused again stays silent.
// 5. A failed fetch (missing section) makes the next poll re-notify old state.
// 6. Anything else (Workflow pauses, blocked cron runs) notifies.
final class AutonomyAlertsTests: XCTestCase {
    func testADreamNotifiesOnceAboutItsProposals() {
        let quiet = DreamRun(id: "d0", status: "completed", approvals: 0, notifiedAt: nil)
        let asking = DreamRun(id: "d1", status: "completed", approvals: 3, notifiedAt: "t1")
        let before = AutonomySnapshot(killSwitch: nil, cronJobs: nil, agents: nil, dreams: [quiet])
        let after = AutonomySnapshot(killSwitch: nil, cronJobs: nil, agents: nil, dreams: [asking, quiet])
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: after), [.dreamApprovals(count: 3)])
        XCTAssertEqual(AutonomySnapshot.alerts(from: after, to: after), [])
    }

    func testFirstSnapshotIsABaseline() throws {
        let now = try snapshot(engaged: true, cronPausedAt: "t1")
        XCTAssertEqual(AutonomySnapshot.alerts(from: nil, to: now), [])
    }

    func testKillSwitchNotifiesOnlyWhenItFlips() throws {
        let off = try snapshot(engaged: false)
        let on = try snapshot(engaged: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: off, to: off), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: off, to: on), [.killSwitch(engaged: true)])
        XCTAssertEqual(AutonomySnapshot.alerts(from: on, to: off), [.killSwitch(engaged: false)])
    }

    func testOperatorPauseDoesNotNotify() throws {
        let before = try snapshot()
        let after = try snapshot(cronOperatorPaused: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: after), [])
    }

    func testAutoPauseNotifiesPerPauseEvent() throws {
        let clear = try snapshot()
        let paused = try snapshot(cronPausedAt: "t1", agentPausedAt: "t1")
        let repaused = try snapshot(cronPausedAt: "t2", agentPausedAt: "t1")
        XCTAssertEqual(
            Set(AutonomySnapshot.alerts(from: clear, to: paused)),
            [.autoPaused(kind: .cronJob, name: "Nightly"), .autoPaused(kind: .agent, name: "Coder")]
        )
        XCTAssertEqual(AutonomySnapshot.alerts(from: paused, to: paused), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: paused, to: repaused), [.autoPaused(kind: .cronJob, name: "Nightly")])
    }

    func testFailedFetchCarriesThePreviousSectionForward() throws {
        let before = try snapshot(engaged: true, cronPausedAt: "t1")
        let partial = AutonomySnapshot(killSwitch: nil, cronJobs: nil, agents: nil)
            .merging(fallback: before)
        XCTAssertEqual(partial, before)
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: partial), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: partial, to: before), [])
    }

    func testSectionSeenForTheFirstTimeIsABaseline() throws {
        let noCron = AutonomySnapshot(
            killSwitch: KillSwitchState(engaged: false, changedBy: nil, changedAt: nil),
            cronJobs: nil, agents: []
        )
        let withCron = try snapshot(cronPausedAt: "t1")
        XCTAssertEqual(AutonomySnapshot.alerts(from: noCron, to: withCron), [])
    }

    // MARK: Fixtures

    private func snapshot(
        engaged: Bool = false,
        cronPausedAt: String? = nil,
        cronOperatorPaused: Bool = false,
        agentPausedAt: String? = nil
    ) throws -> AutonomySnapshot {
        let cronReason = cronPausedAt == nil ? "null" : #""auto_paused_failures""#
        let cron = """
        {"id":"cron_1","name":"Nightly","description":"","schedule":{"kind":"cron","expr":"0 3 * * *"},
         "timezone":null,"target":{"kind":"agent_turn","message":"hi"},
         "enabled":\(cronPausedAt == nil && !cronOperatorPaused),"reentrant":false,
         "state":"\(cronPausedAt == nil && !cronOperatorPaused ? "active" : "paused")",
         "lastRunAt":null,"nextRunAt":null,"lastError":null,"createdAt":"t0","updatedAt":"t0",
         "consecutiveFailures":\(cronPausedAt == nil ? 0 : 3),"failingRunIds":[],
         "pausedReason":\(cronReason),"pausedAt":\(cronPausedAt.map { "\"\($0)\"" } ?? "null")}
        """
        let agentReason = agentPausedAt == nil ? "null" : #""auto_paused_failures""#
        let agent = """
        {"id":"coder","name":"Coder","emoji":"🤖","workspace":"/w","description":"",
         "inboxEnabled":false,"dataCapable":false,"consecutiveFailures":0,"failingRunIds":[],
         "pausedReason":\(agentReason),"pausedAt":\(agentPausedAt.map { "\"\($0)\"" } ?? "null")}
        """
        return AutonomySnapshot(
            killSwitch: KillSwitchState(engaged: engaged, changedBy: nil, changedAt: nil),
            cronJobs: [try decode(CronJob.self, cron)],
            agents: [try decode(AgentSummary.self, agent)]
        )
    }

    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
