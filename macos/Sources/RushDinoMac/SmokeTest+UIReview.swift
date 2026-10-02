import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func renderReviewStates(_ output: URL) throws {
    let plans = AppStore()
    plans.launching = false
    plans.booted = true
    plans.plans = try SeedFixtures.plans()
    plans.selection = .workspace(.plans)
    plans.selectedPlanID = plans.plans[0].planId
    plans.planError = "This plan could not be loaded. Reload and try again."
    try snapshot(RootView(store: plans).environment(\.colorScheme, .light), appearance: .aqua,
                 size: NSSize(width: 900, height: 720), scale: 2,
                 to: output.appendingPathComponent("review-plan-detail-failure.png"))

    let automations = AppStore()
    automations.launching = false
    automations.booted = true
    automations.selection = .workspace(.automations)
    automations.cronJobs = try JSONDecoder().decode([CronJob].self, from: Data(#"""
    [{"id":"review-schedule","name":"Daily project review","description":"Review active work every morning.",
      "schedule":{"kind":"cron","expr":"0 9 * * *"},"enabled":true,"state":"idle",
      "lastError":"Scheduled provider failed","consecutiveFailures":1,"failingRunIds":["run-review-failure"]}]
    """#.utf8))
    try snapshot(RootView(store: automations).environment(\.colorScheme, .light), appearance: .aqua,
                 size: NSSize(width: 1180, height: 780), scale: 2,
                 to: output.appendingPathComponent("review-active-automation-failure.png"))
}
