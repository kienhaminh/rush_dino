import Foundation
import XCTest
@testable import RushDinoCore

// Ways the notification diff can fail:
// 1. The first poll after launch notifies about state that was already there.
// 2. A kill switch that did not change notifies on every poll.
// 3. A cap that stays exceeded notifies on every poll.
// 4. A cap exceeded again on a new day stays silent.
// 5. An operator pause (no reason) notifies as if it were an auto-pause.
// 6. An item resumed and auto-paused again stays silent.
// 7. A failed fetch (missing section) makes the next poll re-notify old state.
// 8. Anything else (Plan pauses, blocked cron runs) notifies.
final class AutonomyAlertsTests: XCTestCase {
    func testFirstSnapshotIsABaseline() throws {
        let now = try snapshot(engaged: true, globalExceeded: true, cronPausedAt: "t1")
        XCTAssertEqual(AutonomySnapshot.alerts(from: nil, to: now), [])
    }

    func testKillSwitchNotifiesOnlyWhenItFlips() throws {
        let off = try snapshot(engaged: false)
        let on = try snapshot(engaged: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: off, to: off), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: off, to: on), [.killSwitch(engaged: true)])
        XCTAssertEqual(AutonomySnapshot.alerts(from: on, to: off), [.killSwitch(engaged: false)])
    }

    func testCapNotifiesOnTheExceededEdgeOnly() throws {
        let under = try snapshot()
        let over = try snapshot(globalExceeded: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: under, to: over), [.capReached(name: "Global")])
        XCTAssertEqual(AutonomySnapshot.alerts(from: over, to: over), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: over, to: under), [])
    }

    func testProjectCapNotifiesWithTheProjectName() throws {
        let under = try snapshot()
        let over = try snapshot(alphaExceeded: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: under, to: over), [.capReached(name: "Alpha")])
    }

    func testCapExceededAgainOnANewDayNotifies() throws {
        let yesterday = try snapshot(day: "2026-09-25", globalExceeded: true)
        let today = try snapshot(day: "2026-09-26", globalExceeded: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: yesterday, to: today), [.capReached(name: "Global")])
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
        let before = try snapshot(engaged: true, globalExceeded: true, cronPausedAt: "t1")
        let partial = AutonomySnapshot(killSwitch: nil, limits: nil, cronJobs: nil, agents: nil)
            .merging(fallback: before)
        XCTAssertEqual(partial, before)
        XCTAssertEqual(AutonomySnapshot.alerts(from: before, to: partial), [])
        XCTAssertEqual(AutonomySnapshot.alerts(from: partial, to: before), [])
    }

    func testSectionSeenForTheFirstTimeIsABaseline() throws {
        let noLimits = AutonomySnapshot(
            killSwitch: KillSwitchState(engaged: false, changedBy: nil, changedAt: nil),
            limits: nil, cronJobs: [], agents: []
        )
        let withLimits = try snapshot(globalExceeded: true)
        XCTAssertEqual(AutonomySnapshot.alerts(from: noLimits, to: withLimits), [])
    }

    // MARK: Fixtures

    private func snapshot(
        day: String = "2026-09-26",
        engaged: Bool = false,
        globalExceeded: Bool = false,
        alphaExceeded: Bool = false,
        cronPausedAt: String? = nil,
        cronOperatorPaused: Bool = false,
        agentPausedAt: String? = nil
    ) throws -> AutonomySnapshot {
        let limits = """
        {"day":"\(day)","resetsAt":"\(day)T23:59:59+07:00","spentUsd":1,"heldUsd":0,"usedUsd":1,
         "calls":{"settled":1,"held":0,"released":0},"tokens":{"prompt":1,"completion":1,"metered":0},
         "caps":[
          {"scope":"global","spentUsd":1,"heldUsd":0,"capUsd":1,"usedUsd":1,"remainingUsd":0,
           "usdExceeded":\(globalExceeded),"capTokens":null,"usedTokens":0,"remainingTokens":null,
           "tokensExceeded":false,"exceeded":\(globalExceeded)},
          {"scope":"project","projectId":"proj_a","projectName":"Alpha",
           "override":{"dailyUsdCap":0.5,"dailyTokensCap":null},
           "spentUsd":0.7,"heldUsd":0,"capUsd":0.5,"usedUsd":0.7,"remainingUsd":0,
           "usdExceeded":\(alphaExceeded),"capTokens":null,"usedTokens":0,"remainingTokens":null,
           "tokensExceeded":false,"exceeded":\(alphaExceeded)}]}
        """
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
            limits: try decode(LimitsToday.self, limits),
            cronJobs: [try decode(CronJob.self, cron)],
            agents: [try decode(AgentSummary.self, agent)]
        )
    }

    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
