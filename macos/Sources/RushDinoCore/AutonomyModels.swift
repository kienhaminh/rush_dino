import Foundation

/// `GET/POST /api/system/kill-switch`.
public struct KillSwitchState: Decodable, Equatable, Sendable {
    public let engaged: Bool
    public let changedBy: String?
    public let changedAt: String?
    public let pausedPlans: [String]?
    public let resumedPlans: [String]?

    public init(engaged: Bool, changedBy: String?, changedAt: String?) {
        self.engaged = engaged
        self.changedBy = changedBy
        self.changedAt = changedAt
        pausedPlans = nil
        resumedPlans = nil
    }
}

/// `GET /api/limits/today`: spend from the ledger that enforces the caps.
public struct LimitsToday: Decodable, Equatable, Sendable {
    public let day: String
    public let resetsAt: String?
    public let spentUsd: Double
    public let heldUsd: Double
    public let usedUsd: Double
    public let caps: [CapEntry]

    public var global: CapEntry? { caps.first { $0.scope == "global" } }
    public var projects: [CapEntry] { caps.filter { $0.scope == "project" } }

    public func project(_ id: String) -> CapEntry? {
        caps.first { $0.projectId == id }
    }
}

public struct CapOverride: Decodable, Equatable, Sendable {
    public let dailyUsdCap: Double?
    public let dailyTokensCap: Int?
}

/// One cap scope. `capUsd` / `capTokens` are the effective caps; nil means no cap.
public struct CapEntry: Decodable, Equatable, Identifiable, Sendable {
    public let scope: String
    public let projectId: String?
    public let projectName: String?
    public let override: CapOverride?
    public let usedUsd: Double
    public let capUsd: Double?
    public let usdExceeded: Bool
    public let usedTokens: Int
    public let capTokens: Int?
    public let tokensExceeded: Bool
    public let exceeded: Bool

    public var id: String { projectId.map { "project:\($0)" } ?? scope }
    public var displayName: String { projectName ?? scope.capitalized }

    enum CodingKeys: String, CodingKey {
        case scope, projectId, projectName, override, usedUsd, capUsd, usdExceeded
        case usedTokens, capTokens, tokensExceeded, exceeded
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        scope = try container.decode(String.self, forKey: .scope)
        projectId = try container.decodeIfPresent(String.self, forKey: .projectId)
        projectName = try container.decodeIfPresent(String.self, forKey: .projectName)
        override = try container.decodeIfPresent(CapOverride.self, forKey: .override)
        usedUsd = try container.decodeIfPresent(Double.self, forKey: .usedUsd) ?? 0
        capUsd = try container.decodeIfPresent(Double.self, forKey: .capUsd)
        usedTokens = try container.decodeIfPresent(Int.self, forKey: .usedTokens) ?? 0
        capTokens = try container.decodeIfPresent(Int.self, forKey: .capTokens)
        exceeded = try container.decodeIfPresent(Bool.self, forKey: .exceeded) ?? false
        usdExceeded = try container.decodeIfPresent(Bool.self, forKey: .usdExceeded) ?? exceeded
        tokensExceeded = try container.decodeIfPresent(Bool.self, forKey: .tokensExceeded) ?? false
    }
}

/// Failure counters flattened into cron jobs and Agents.
public struct ItemHealth: Decodable, Hashable, Sendable {
    public let consecutiveFailures: Int
    public let failingRunIds: [String]
    public let pausedReason: String?
    public let pausedAt: String?

    public static let healthy = ItemHealth(consecutiveFailures: 0, failingRunIds: [], pausedReason: nil, pausedAt: nil)

    public var autoPaused: Bool { pausedReason == PauseReason.autoPausedFailures }

    public init(consecutiveFailures: Int, failingRunIds: [String], pausedReason: String?, pausedAt: String?) {
        self.consecutiveFailures = consecutiveFailures
        self.failingRunIds = failingRunIds
        self.pausedReason = pausedReason
        self.pausedAt = pausedAt
    }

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

public struct CronJobListResponse: Decodable, Sendable {
    public let items: [CronJob]
}

public struct CronJob: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let description: String
    public let schedule: JSONValue
    public let target: JSONValue
    public let enabled: Bool
    public let state: String
    public let lastRunAt: String?
    public let nextRunAt: String?
    public let lastError: String?
    public let health: ItemHealth

    enum CodingKeys: String, CodingKey {
        case id, name, description, schedule, target, enabled, state, lastRunAt, nextRunAt, lastError
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        name = try container.decode(String.self, forKey: .name)
        description = try container.decodeIfPresent(String.self, forKey: .description) ?? ""
        schedule = try container.decodeIfPresent(JSONValue.self, forKey: .schedule) ?? .null
        target = try container.decodeIfPresent(JSONValue.self, forKey: .target) ?? .null
        enabled = try container.decode(Bool.self, forKey: .enabled)
        state = try container.decode(String.self, forKey: .state)
        lastRunAt = try container.decodeIfPresent(String.self, forKey: .lastRunAt)
        nextRunAt = try container.decodeIfPresent(String.self, forKey: .nextRunAt)
        lastError = try container.decodeIfPresent(String.self, forKey: .lastError)
        health = try ItemHealth(from: decoder)
    }

    public var scheduleLabel: String {
        switch schedule["kind"]?.stringValue {
        case "cron": schedule["expr"]?.stringValue ?? "cron"
        case "at": "once at \(schedule["run_at"]?.stringValue ?? "?")"
        case "every":
            if case .number(let seconds) = schedule["interval_seconds"] ?? .null {
                "every \(Int(seconds))s"
            } else {
                "every"
            }
        default: "unscheduled"
        }
    }
}

/// Why a Plan waits, or why a cron job or Agent is paused.
public enum PauseReason {
    public static let paused = "paused"
    public static let budgetExhausted = "budget_exhausted"
    public static let killSwitch = "kill_switch"
    public static let autoPausedFailures = "auto_paused_failures"
    public static let agentPaused = "agent_paused"

    /// Badge text for a system pause reason; nil for other reasons.
    public static func label(_ reason: String?) -> String? {
        switch reason {
        case budgetExhausted: "Budget"
        case killSwitch: "Master switch off"
        case autoPausedFailures: "Auto-paused: failures"
        case agentPaused: "Agent paused"
        case paused: "Paused"
        default: nil
        }
    }

    /// Sentence for a Plan's detail view; nil for reasons without one.
    public static func explanation(_ reason: String?) -> String? {
        switch reason {
        case budgetExhausted: "Paused: a daily spend cap was reached. Resume after it resets or is raised."
        case killSwitch: "Paused by the master switch. Turning it on resumes this plan."
        case autoPausedFailures: "Paused after repeated failures."
        case agentPaused: "Failed: its Agent is auto-paused. Resume the Agent, then retry."
        default: nil
        }
    }
}

/// `POST /api/conversations/:id/epoch/refresh`.
public struct EpochRefresh: Decodable, Sendable {
    public let epochId: String
    public let previousEpochId: String?
    public let pendingChanges: Bool
}
