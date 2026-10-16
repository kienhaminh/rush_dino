import Foundation

public enum PausedItemKind: String, Hashable, Sendable {
    case cronJob, agent
}

/// The only events the desktop notifies about.
public enum AutonomyAlert: Hashable, Sendable {
    case killSwitch(engaged: Bool)
    case autoPaused(kind: PausedItemKind, name: String)

    public var title: String {
        switch self {
        case .killSwitch(let engaged): engaged ? "Master switch off" : "Master switch on"
        case .autoPaused(.cronJob, _): "Automation auto-paused"
        case .autoPaused(.agent, _): "Agent auto-paused"
        }
    }

    public var body: String {
        switch self {
        case .killSwitch(true): "All autonomous work is off."
        case .killSwitch(false): "Autonomous work can run again."
        case .autoPaused(_, let name): "\(name) failed repeatedly and was paused."
        }
    }
}

/// What a poll saw. A nil section was not fetched and is never diffed.
public struct AutonomySnapshot: Equatable, Sendable {
    struct PausedItem: Hashable {
        let kind: PausedItemKind
        let id: String
        let name: String
        let pausedAt: String?
    }

    var killSwitchEngaged: Bool?
    var cronPaused: Set<PausedItem>?
    var agentsPaused: Set<PausedItem>?

    public init(killSwitch: KillSwitchState?, cronJobs: [CronJob]?, agents: [AgentSummary]?) {
        killSwitchEngaged = killSwitch?.engaged
        cronPaused = cronJobs.map { jobs in
            Set(jobs.filter(\.health.autoPaused).map {
                PausedItem(kind: .cronJob, id: $0.id, name: $0.name, pausedAt: $0.health.pausedAt)
            })
        }
        agentsPaused = agents.map { agents in
            Set(agents.filter(\.health.autoPaused).map {
                PausedItem(kind: .agent, id: $0.id, name: $0.name, pausedAt: $0.health.pausedAt)
            })
        }
    }

    /// Keeps the previous value of every section this poll could not fetch.
    public func merging(fallback previous: AutonomySnapshot?) -> AutonomySnapshot {
        guard let previous else { return self }
        var merged = self
        merged.killSwitchEngaged = killSwitchEngaged ?? previous.killSwitchEngaged
        merged.cronPaused = cronPaused ?? previous.cronPaused
        merged.agentsPaused = agentsPaused ?? previous.agentsPaused
        return merged
    }

    public static func alerts(from old: AutonomySnapshot?, to new: AutonomySnapshot) -> [AutonomyAlert] {
        guard let old else { return [] }
        var alerts: [AutonomyAlert] = []
        if let before = old.killSwitchEngaged, let after = new.killSwitchEngaged, before != after {
            alerts.append(.killSwitch(engaged: after))
        }
        for (before, after) in [(old.cronPaused, new.cronPaused), (old.agentsPaused, new.agentsPaused)] {
            guard let before, let after else { continue }
            for item in after.subtracting(before).sorted(by: { $0.id < $1.id }) {
                alerts.append(.autoPaused(kind: item.kind, name: item.name))
            }
        }
        return alerts
    }
}
