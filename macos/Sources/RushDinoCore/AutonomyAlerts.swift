import Foundation

public enum PausedItemKind: String, Hashable, Sendable {
    case agent
}

/// The only events the desktop notifies about.
public enum AutonomyAlert: Hashable, Sendable {
    case autoPaused(kind: PausedItemKind, name: String)
    /// A dream left changes waiting for approval; one per dream.
    case dreamApprovals(count: Int)

    public var title: String {
        switch self {
        case .autoPaused(.agent, _): "Agent auto-paused"
        case .dreamApprovals: "Learning needs your approval"
        }
    }

    public var body: String {
        switch self {
        case .autoPaused(_, let name): "\(name) failed repeatedly and was paused."
        case .dreamApprovals(let count):
            count == 1 ? "A dream proposed 1 change. Review it on Learning." : "A dream proposed \(count) changes. Review them on Learning."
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

    var agentsPaused: Set<PausedItem>?
    /// Dreams that notified, with their proposal counts.
    var dreamsNotified: [String: Int]?

    public init(
        agents: [AgentSummary]?, dreams: [DreamRun]? = nil
    ) {
        dreamsNotified = dreams.map { runs in
            Dictionary(
                runs.filter { $0.notifiedAt != nil }.map { ($0.id, $0.approvals ?? 0) },
                uniquingKeysWith: { first, _ in first }
            )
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
        merged.agentsPaused = agentsPaused ?? previous.agentsPaused
        merged.dreamsNotified = dreamsNotified ?? previous.dreamsNotified
        return merged
    }

    public static func alerts(from old: AutonomySnapshot?, to new: AutonomySnapshot) -> [AutonomyAlert] {
        guard let old else { return [] }
        var alerts: [AutonomyAlert] = []
        if let before = old.agentsPaused, let after = new.agentsPaused {
            for item in after.subtracting(before).sorted(by: { $0.id < $1.id }) {
                alerts.append(.autoPaused(kind: item.kind, name: item.name))
            }
        }
        if let before = old.dreamsNotified, let after = new.dreamsNotified {
            for (id, count) in after.sorted(by: { $0.key < $1.key }) where before[id] == nil {
                alerts.append(.dreamApprovals(count: count))
            }
        }
        return alerts
    }
}
