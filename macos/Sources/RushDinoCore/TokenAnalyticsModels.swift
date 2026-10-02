import Foundation

/// One cohort of `/api/metrics/compare`; nil and empty fields do not filter.
public struct CohortFilter: Hashable, Sendable {
    public var model: String?
    public var provider: String?
    public var agentId: String?
    public var epochId: String?
    public var purposes: [String]
    public var projectId: String?
    public var conversationId: String?
    public var from: Date?
    public var to: Date?

    public init(
        model: String? = nil,
        provider: String? = nil,
        agentId: String? = nil,
        epochId: String? = nil,
        purposes: [String] = [],
        projectId: String? = nil,
        conversationId: String? = nil,
        from: Date? = nil,
        to: Date? = nil
    ) {
        self.model = model
        self.provider = provider
        self.agentId = agentId
        self.epochId = epochId
        self.purposes = purposes
        self.projectId = projectId
        self.conversationId = conversationId
        self.from = from
        self.to = to
    }

    /// `key=value` pairs, each key prefixed with `prefix` (`a.`, `b.` or none).
    public func queryItems(prefix: String = "") -> [String] {
        let items: [(String, String?)] = [
            ("model", model),
            ("provider", provider),
            ("agentId", agentId),
            ("epochId", epochId),
            ("purpose", purposes.isEmpty ? nil : purposes.joined(separator: ",")),
            ("projectId", projectId),
            ("conversationId", conversationId),
            ("from", from?.ISO8601Format()),
            ("to", to?.ISO8601Format()),
        ]
        return items.compactMap { key, value in
            guard let value, !value.isEmpty else { return nil }
            return "\(prefix)\(key)=\(APIClient.pathSegment(value))"
        }
    }
}

extension MetricsRange {
    /// Start of the window ending at `now`.
    public func since(_ now: Date = Date()) -> Date {
        switch self {
        case .day: now.addingTimeInterval(-86_400)
        case .week: now.addingTimeInterval(-7 * 86_400)
        case .month: now.addingTimeInterval(-30 * 86_400)
        }
    }
}

/// A dimension `groupBy` splits cohorts on.
public enum CohortDimension: String, CaseIterable, Identifiable, Sendable {
    case model, provider, agent, epoch, purpose, project, conversation, day
    public var id: String { rawValue }
}

public enum MetricsQueries {
    public static func compare(shared: CohortFilter, a: CohortFilter, b: CohortFilter) -> String {
        let items = shared.queryItems() + a.queryItems(prefix: "a.") + b.queryItems(prefix: "b.")
        return "/api/metrics/compare?" + items.joined(separator: "&")
    }

    public static func groups(by dimension: CohortDimension, filter: CohortFilter) -> String {
        let items = filter.queryItems() + ["groupBy=\(dimension.rawValue)"]
        return "/api/metrics/compare?" + items.joined(separator: "&")
    }

    public static func bottlenecks(filter: CohortFilter) -> String {
        let items = filter.queryItems()
        return "/api/metrics/bottlenecks" + (items.isEmpty ? "" : "?" + items.joined(separator: "&"))
    }
}

public struct TokenTotals: Decodable, Equatable, Sendable {
    public let prompt: Int
    public let completion: Int
    public let cacheRead: Int
    public let cacheWrite: Int
}

public struct TokensPerTurn: Decodable, Equatable, Sendable {
    public let prompt: Double?
    public let completion: Double?
    public let cacheRead: Double?
    public let cacheWrite: Double?
}

/// Figures of one cohort; rates and per-turn values are nil without a denominator.
public struct CohortFigures: Decodable, Equatable, Sendable {
    public let calls: Int
    public let turns: Int
    public let toolCalls: Int
    public let failures: Int
    public let tokens: TokenTotals
    public let costMicroUsd: Int
    public let tokensPerTurn: TokensPerTurn
    public let cacheHitRate: Double?
    public let costPerTurnMicroUsd: Double?
    public let latencyP50Ms: Double?
    public let latencyP95Ms: Double?
    public let llmIterationsPerTurn: Double?
    public let toolCallsPerTurn: Double?
    public let failureRate: Double?
    public let failureRateByClass: [String: Double]
    public let meanPromptBreakdown: [String: Double]
    public let sampleTraceIds: [String]

    /// Mean prompt tokens per call times calls, per breakdown part.
    public var promptBreakdownTotals: [String: Double] {
        meanPromptBreakdown.mapValues { $0 * Double(calls) }
    }
}

public struct CohortDelta: Decodable, Equatable, Sendable {
    public let calls: Int
    public let turns: Int
    public let toolCalls: Int
    public let tokensPerTurn: TokensPerTurn
    public let cacheHitRate: Double?
    public let costPerTurnMicroUsd: Double?
    public let latencyP50Ms: Double?
    public let latencyP95Ms: Double?
    public let llmIterationsPerTurn: Double?
    public let toolCallsPerTurn: Double?
    public let failureRate: Double?
    public let failureRateByClass: [String: Double?]
    public let meanPromptBreakdown: [String: Double?]
}

public struct Cohort: Decodable, Equatable, Sendable {
    public let figures: CohortFigures
}

public struct CohortGroup: Decodable, Equatable, Sendable, Identifiable {
    public let key: String?
    public let figures: CohortFigures
    public var id: String { key ?? "" }
}

public struct CompareResponse: Decodable, Equatable, Sendable {
    public let rolledUpThrough: String?
    public let a: Cohort?
    public let b: Cohort?
    public let delta: CohortDelta?
    public let groupBy: String?
    public let groups: [CohortGroup]?
}

/// Breakdown parts in stacking order; `skillIndex` and `agentIndex` sit inside `l2Slow`.
public enum PromptPart: String, CaseIterable, Identifiable, Sendable {
    case l1Static, l2Slow, l3Fast, toolDefinitions, history, ephemeralContext, toolResults, unattributed
    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .l1Static: "L1 static"
        case .l2Slow: "L2 slow"
        case .l3Fast: "L3 fast"
        case .toolDefinitions: "Tool definitions"
        case .history: "History"
        case .ephemeralContext: "Ephemeral context"
        case .toolResults: "Tool results"
        case .unattributed: "Unattributed"
        }
    }
}

public struct PromptPartItem: Decodable, Equatable, Sendable, Identifiable {
    public let part: String
    public let tokens: Int
    public let share: Double?
    public let within: String?
    public let traceIds: [String]
    public var id: String { part }
}

public struct ToolBottleneck: Decodable, Equatable, Sendable, Identifiable {
    public let name: String
    public let calls: Int
    public let resultTokens: Int
    public let meanResultTokens: Double
    public let carriedTokens: Int
    public let traceIds: [String]
    public var id: String { name }
}

public struct SkillBottleneck: Decodable, Equatable, Sendable, Identifiable {
    public let name: String
    public let indexEntryTokens: Int
    public let indexTokens: Int
    public let reads: Int
    public let readTokens: Int
    public let turnsWithRead: Int
    public let turnsWithoutRead: Int
    public let meanTurnTokensWithRead: Double?
    public let meanTurnTokensWithoutRead: Double?
    public let traceIds: [String]
    public var id: String { name }
}

public struct SkillSection: Decodable, Equatable, Sendable {
    public let note: String
    public let items: [SkillBottleneck]
}

public struct CacheBreakItem: Decodable, Equatable, Sendable, Identifiable {
    public let conversationId: String
    public let agentId: String?
    public let breaks: Int
    public let cacheWriteTokensAfter: Int
    public let traceIds: [String]
    public var id: String { conversationId + "/" + (agentId ?? "") }
}

public struct LoopItem: Decodable, Equatable, Sendable, Identifiable {
    public let traceId: String
    public let conversationId: String?
    public let agentId: String?
    public let llmCalls: Int
    public let toolCalls: Int
    public let promptTokens: Int
    public let completionTokens: Int
    public let totalTokens: Int
    public let startedAt: String
    public var id: String { traceId }
}

public struct BottlenecksResponse: Decodable, Equatable, Sendable {
    public let promptParts: [PromptPartItem]
    public let tools: [ToolBottleneck]
    public let skills: SkillSection
    public let cacheBreaks: [CacheBreakItem]
    public let loops: [LoopItem]
}

public struct EpochListItem: Decodable, Equatable, Sendable, Identifiable {
    public let epochId: String
    public let digest: String
    public let boundAt: String
    public let staticTokens: Int
    public let skills: Int
    public let agents: Int
    public var id: String { epochId }
}

public struct EpochListResponse: Decodable, Equatable, Sendable {
    public let items: [EpochListItem]
}

public struct EpochLayerDiff: Decodable, Equatable, Sendable, Identifiable {
    public let layer: String
    public let changed: Bool
    public let tokensA: Int
    public let tokensB: Int
    public let addedLines: [String]
    public let removedLines: [String]
    public var id: String { layer }
}

public struct NamedTokens: Decodable, Equatable, Sendable, Identifiable {
    public let name: String
    public let tokens: Int
    public var id: String { name }
}

public struct NamedChange: Decodable, Equatable, Sendable, Identifiable {
    public let name: String
    public let tokensA: Int
    public let tokensB: Int
    public let delta: Int
    public var id: String { name }
}

public struct NamedDiff: Decodable, Equatable, Sendable {
    public let added: [NamedTokens]
    public let removed: [NamedTokens]
    public let changed: [NamedChange]
}

public struct TokenPair: Decodable, Equatable, Sendable {
    public let a: Int
    public let b: Int
    public let delta: Int
}

public struct PerCall: Decodable, Equatable, Sendable {
    public let a: Double?
    public let b: Double?
    public let delta: Double?
}

public struct EpochMeasured: Decodable, Equatable, Sendable {
    public let promptTokensPerCall: PerCall
    public let a: CohortFigures
    public let b: CohortFigures
    public let delta: CohortDelta
}

public struct EpochDiffResponse: Decodable, Equatable, Sendable {
    public let epochA: String
    public let epochB: String
    public let empty: Bool
    public let layers: [EpochLayerDiff]
    public let skills: NamedDiff
    public let agents: NamedDiff
    public let toolDigestChanged: Bool
    public let staticTokens: TokenPair
    public let agentPromptTokens: TokenPair
    public let measured: EpochMeasured?
}

/// Signed deltas for B − A columns: "+2,800", "−400", "0", or "—" when unknown.
public enum DeltaFormat {
    public static func tokens(_ value: Double?) -> String {
        guard let value else { return "—" }
        let rounded = value.rounded()
        if rounded == 0 { return "0" }
        let magnitude = Int(abs(rounded)).formatted(.number.grouping(.automatic).locale(Locale(identifier: "en_US")))
        return (rounded > 0 ? "+" : "−") + magnitude
    }

    /// A fractional delta to one decimal, e.g. "+1.5" iterations per turn.
    public static func decimal(_ value: Double?) -> String {
        guard let value else { return "—" }
        let tenths = (value * 10).rounded() / 10
        if tenths == 0 { return "0" }
        let magnitude = abs(tenths).formatted(.number.precision(.fractionLength(0...1)).locale(Locale(identifier: "en_US")))
        return (tenths > 0 ? "+" : "−") + magnitude
    }

    public static func milliseconds(_ value: Double?) -> String {
        guard value != nil else { return "—" }
        return tokens(value) + " ms"
    }

    /// A rate delta in percentage points, e.g. "−33.3 pp".
    public static func points(_ value: Double?) -> String {
        guard let value else { return "—" }
        let points = (value * 1000).rounded() / 10
        if points == 0 { return "0 pp" }
        let magnitude = abs(points).formatted(.number.precision(.fractionLength(1)).locale(Locale(identifier: "en_US")))
        return (points > 0 ? "+" : "−") + magnitude + " pp"
    }

    /// Micro-USD per turn as dollars, e.g. "+$0.0084".
    public static func microUsd(_ value: Double?) -> String {
        guard let value else { return "—" }
        let dollars = value / 1_000_000
        if dollars == 0 { return "$0" }
        let magnitude = abs(dollars).formatted(.number.precision(.fractionLength(4)).locale(Locale(identifier: "en_US")))
        return (dollars > 0 ? "+$" : "−$") + magnitude
    }

    /// Whether a delta is an improvement for a figure where lower is better.
    public static func isImprovement(_ value: Double?, lowerIsBetter: Bool = true) -> Bool? {
        guard let value, value != 0 else { return nil }
        return lowerIsBetter ? value < 0 : value > 0
    }
}

extension APIClient {
    public func getPendingEpochDiff(conversationID: String) async throws -> EpochDiffResponse {
        try await get("/api/conversations/\(Self.pathSegment(conversationID))/epoch/diff")
    }

    public func compareCohorts(shared: CohortFilter, a: CohortFilter, b: CohortFilter) async throws -> CompareResponse {
        try await get(MetricsQueries.compare(shared: shared, a: a, b: b))
    }

    public func cohortGroups(by dimension: CohortDimension, filter: CohortFilter) async throws -> [CohortGroup] {
        let response: CompareResponse = try await get(MetricsQueries.groups(by: dimension, filter: filter))
        return response.groups ?? []
    }

    public func getBottlenecks(_ filter: CohortFilter) async throws -> BottlenecksResponse {
        try await get(MetricsQueries.bottlenecks(filter: filter))
    }

    public func getEpochs(conversationID: String) async throws -> EpochListResponse {
        try await get("/api/epochs?conversationId=\(Self.pathSegment(conversationID))")
    }

    public func getEpochDiff(_ a: String, _ b: String) async throws -> EpochDiffResponse {
        try await get("/api/epochs/\(Self.pathSegment(a))/diff/\(Self.pathSegment(b))")
    }
}
