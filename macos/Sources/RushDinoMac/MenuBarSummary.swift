import Foundation
import RushDinoCore

/// The status lines in the menu-bar menu, derived from state the app already polls.
struct MenuBarSummary: Equatable {
    var server: String
    var agents: String?
    var mainChat: String?
    var backgroundWork: String?
    var questions: String?
    var usage: String?

    init(
        booted: Bool,
        bootFailure: String?,
        agents: [AgentSummary],
        chatBusy: Bool,
        backgroundRuns: [BackgroundRun],
        waitingQuestions: Int,
        usage: MetricsTotals?
    ) {
        if bootFailure != nil {
            server = "Server: failed to start"
        } else if booted {
            server = "Server: running"
        } else {
            server = "Server: starting…"
        }
        guard booted, bootFailure == nil else { return }

        let paused = agents.filter(\.health.autoPaused).count
        if !agents.isEmpty {
            let count = Self.plural(agents.count, "agent")
            self.agents = paused > 0 ? "\(count), \(paused) auto-paused" : count
        }
        mainChat = chatBusy ? "Main is working" : nil
        let active = backgroundRuns.filter(\.isActive).count
        backgroundWork = "Background work: \(active) running"
        questions = waitingQuestions > 0
            ? "\(Self.plural(waitingQuestions, "question")) waiting for you"
            : nil
        if let usage {
            self.usage = "24h: \(MetricsFormat.compact(usage.totalTokens)) tokens · \(MetricsFormat.cost(usage.estimatedCostUsd + usage.serviceCostUsd))"
        }
    }

    private static func plural(_ count: Int, _ noun: String) -> String {
        "\(count) \(noun)\(count == 1 ? "" : "s")"
    }
}
