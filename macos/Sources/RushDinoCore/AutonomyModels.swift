import Foundation

/// `GET/POST /api/system/kill-switch`.
public struct KillSwitchState: Decodable, Equatable, Sendable {
    public let engaged: Bool
    public let changedBy: String?
    public let changedAt: String?

    public init(engaged: Bool, changedBy: String?, changedAt: String?) {
        self.engaged = engaged
        self.changedBy = changedBy
        self.changedAt = changedAt
    }
}

/// Failure counters flattened into Agents.
public struct ItemHealth: Decodable, Hashable, Sendable {
    public let consecutiveFailures: Int
    public let failingRunIds: [String]
    public let pausedReason: String?
    public let pausedAt: String?

    public var autoPaused: Bool { pausedReason == PauseReason.autoPausedFailures }

    enum CodingKeys: String, CodingKey {
        case consecutiveFailures, failingRunIds, pausedReason, pausedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        consecutiveFailures = try container.decodeIfPresent(Int.self, forKey: .consecutiveFailures) ?? 0
        failingRunIds = try container.decodeIfPresent([String].self, forKey: .failingRunIds) ?? []
        pausedReason = try container.decodeIfPresent(String.self, forKey: .pausedReason)
        pausedAt = try container.decodeIfPresent(String.self, forKey: .pausedAt)
    }
}

/// Why an Agent is paused.
public enum PauseReason {
    public static let autoPausedFailures = "auto_paused_failures"
}
