import Foundation
import XCTest
import RushDinoCore
@testable import RushDinoMac

@MainActor
final class MenuBarSummaryTests: XCTestCase {
    func testStartingShowsOnlyServerLine() {
        let summary = MenuBarSummary(
            booted: false, bootFailure: nil, agents: [], chatBusy: false,
            backgroundRuns: [], waitingQuestions: 3, usage: nil
        )
        XCTAssertEqual(summary.server, "Server: starting…")
        XCTAssertNil(summary.backgroundWork)
        XCTAssertNil(summary.questions)
    }

    func testFailureWinsOverBooted() {
        let summary = MenuBarSummary(
            booted: true, bootFailure: "port in use", agents: [], chatBusy: true,
            backgroundRuns: [], waitingQuestions: 0, usage: nil
        )
        XCTAssertEqual(summary.server, "Server: failed to start")
        XCTAssertNil(summary.mainChat)
    }

    func testRunningSummaryCountsLiveState() throws {
        let agents = try WorkspaceFixtures.team()
        let runs = try JSONDecoder().decode([BackgroundRun].self, from: Data("""
        [
          {"id": "a", "kind": "task", "state": "running", "title": "A", "createdAt": "", "updatedAt": ""},
          {"id": "b", "kind": "task", "state": "awaiting_input", "title": "B", "createdAt": "", "updatedAt": ""},
          {"id": "c", "kind": "task", "state": "completed", "title": "C", "createdAt": "", "updatedAt": ""}
        ]
        """.utf8))
        let summary = MenuBarSummary(
            booted: true, bootFailure: nil, agents: agents, chatBusy: true,
            backgroundRuns: runs, waitingQuestions: 1, usage: nil
        )
        XCTAssertEqual(summary.server, "Server: running")
        let paused = agents.filter(\.health.autoPaused).count
        XCTAssertGreaterThan(paused, 0)
        XCTAssertEqual(summary.agents, "\(agents.count) agents, \(paused) auto-paused")
        XCTAssertEqual(summary.mainChat, "Main is working")
        XCTAssertEqual(summary.backgroundWork, "Background work: 2 running")
        XCTAssertEqual(summary.questions, "1 question waiting for you")
        XCTAssertNil(summary.usage)
    }
}
