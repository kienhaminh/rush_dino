import Foundation

public enum PausedItemKind: String, Hashable, Sendable {
    case cronJob, agent
}

/// The only events the desktop notifies about.
public enum AutonomyAlert: Hashable, Sendable {
    case killSwitch(engaged: Bool)
    case capReached(name: String)
    case autoPaused(kind: PausedItemKind, name: String)
    case configurationChanged(conversation: String)

    public var title: String {
        switch self {
        case .killSwitch(let engaged): engaged ? "Master switch off" : "Master switch on"
        case .capReached: "Daily spend cap reached"
        case .autoPaused(.cronJob, _): "Automation auto-paused"
        case .autoPaused(.agent, _): "Agent auto-paused"
        case .configurationChanged: "Configuration updated"
        }
    }

    public var body: String {
        switch self {
        case .killSwitch(true): "All autonomous work is off."
        case .killSwitch(false): "Autonomous work can run again."
        case .capReached(let name): "\(name): background work stops until the cap resets or is raised."
        case .autoPaused(_, let name): "\(name) failed repeatedly and was paused."
        case .configurationChanged(let conversation):
            "\(conversation): updates are saved and will be picked up automatically. View details in Metrics → Changes."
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

    struct Caps: Equatable {
        let day: String
        let exceeded: [String: String]
    }

    var killSwitchEngaged: Bool?
    var caps: Caps?
    var cronPaused: Set<PausedItem>?
    var agentsPaused: Set<PausedItem>?

    public init(killSwitch: KillSwitchState?, limits: LimitsToday?, cronJobs: [CronJob]?, agents: [AgentSummary]?) {
        killSwitchEngaged = killSwitch?.engaged
        caps = limits.map { limits in
            Caps(
                day: limits.day,
                exceeded: Dictionary(
                    limits.caps.filter(\.exceeded).map { ($0.id, $0.displayName) },
                    uniquingKeysWith: { first, _ in first }
                )
            )
        }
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
        merged.caps = caps ?? previous.caps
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
        if let before = old.caps, let after = new.caps {
            let known = before.day == after.day ? before.exceeded : [:]
            for (key, name) in after.exceeded.sorted(by: { $0.key < $1.key }) where known[key] == nil {
                alerts.append(.capReached(name: name))
            }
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
