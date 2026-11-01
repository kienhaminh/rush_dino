import Foundation

/// Time window for `/api/metrics`.
public enum MetricsRange: String, CaseIterable, Sendable {
    case day = "24h"
    case week = "7d"
    case month = "30d"

    public var label: String {
        switch self {
        case .day: "24 hours"
        case .week: "7 days"
        case .month: "30 days"
        }
    }
}

public struct MetricsResponse: Decodable, Sendable {
    public let range: String
    public let bucketUnit: String
    public let since: String
    public let totals: MetricsTotals
    public let timeline: [MetricsBucket]
    public let models: [ModelMetrics]
    public let tools: [ToolMetrics]
    public let toolQuality: ToolQualityMetrics?
    public let services: [ServiceMetrics]
    public let subscriptions: [SubscriptionMetrics]
    public let runStates: [LabelCount]
    public let runKinds: [LabelCount]
    public let workflowStates: [LabelCount]
    public let cronStatuses: [LabelCount]
    public let logLevels: [LabelCount]
}

public struct MetricsTotals: Decodable, Sendable {
    public let conversations: Int
    public let messages: Int
    public let llmCalls: Int
    public let promptTokens: Int
    public let completionTokens: Int
    public let cacheReadTokens: Int
    public let totalTokens: Int
    public let estimatedCostUsd: Double
    public let serviceCostUsd: Double
    public let unpricedServiceRequests: Int
    public let avgTtftMs: Double?
    public let avgLatencyMs: Double?
    public let runs: Int
    public let failedRuns: Int
    public let toolCalls: Int
    public let toolErrors: Int
    public let workflows: Int
    public let cronRuns: Int
    public let logErrors: Int
}

public struct MetricsBucket: Decodable, Sendable, Identifiable {
    public let bucket: String
    public let llmCalls: Int
    public let promptTokens: Int
    public let completionTokens: Int
    public let cacheReadTokens: Int
    public let costUsd: Double
    public let avgTtftMs: Double?
    public let avgLatencyMs: Double?
    public let runs: Int
    public let failedRuns: Int
    public let toolCalls: Int
    public let toolErrors: Int
    public var id: String { bucket }
}

public struct ModelMetrics: Decodable, Sendable, Identifiable {
    public let provider: String
    public let model: String
    public let calls: Int
    public let promptTokens: Int
    public let completionTokens: Int
    public let totalTokens: Int
    public let costUsd: Double
    public var id: String { "\(provider)/\(model)" }
}

public struct ToolMetrics: Decodable, Sendable, Identifiable {
    public let name: String
    public let calls: Int
    public let errors: Int
    public let avgDurationMs: Double?
    public var id: String { name }
}

public struct LabelCount: Decodable, Sendable, Identifiable {
    public let label: String
    public let count: Int
    public var id: String { label }
}

public struct ServiceMetrics: Decodable, Sendable, Identifiable {
    public let service: String
    public let operation: String
    public let requests: Int
    public let unpricedRequests: Int
    public let costUsd: Double
    public var id: String { "\(service)/\(operation)" }
}

public struct SubscriptionMetrics: Decodable, Sendable, Identifiable {
    public let profileId: String
    public let profileName: String
    public let provider: String
    public let planType: String?
    public let status: String
    public let observedAt: String?
    public let error: String?
    public let windows: [SubscriptionQuotaWindow]
    public var id: String { profileId }
}

public struct SubscriptionQuotaWindow: Decodable, Sendable, Identifiable {
    public let id: String
    public let label: String
    public let usedPercent: Double
    public let windowDurationMins: Int?
    public let resetsAt: String?
    public var remainingPercent: Double { max(0, 100 - usedPercent) }
}
