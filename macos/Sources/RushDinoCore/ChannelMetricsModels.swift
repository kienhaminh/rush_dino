import Foundation

public struct ChannelMetricsResponse: Decodable, Sendable {
    public let range: String
    public let bucketUnit: String
    public let since: String
    public let generatedAt: String
    public let connection: ChannelConnectionMetrics
    public let totals: ChannelMetricsTotals
    public let timeline: [ChannelMetricsBucket]
    public let conversations: [ChannelConversationMetrics]
    public let models: [ChannelModelMetrics]
}

public struct ChannelConnectionMetrics: Decodable, Sendable {
    public let state: String
    public let botUsername: String?
    public let lastReceivedAt: String?
    public let lastSentAt: String?
    public let disconnects: Int
    public let lastError: String?
}

public struct ChannelMetricsTotals: Decodable, Sendable {
    public let receivedMessages: Int
    public let replies: Int
    public let activeConversations: Int
    public let activeParticipants: Int
    public let directReplies: Int
    public let proactiveReplies: Int
    public let silentTurns: Int
    public let cooldownSkips: Int
    public let mentionsOnlySkips: Int
    public let failedRuns: Int
    public let pendingReplies: Int
    public let retryingReplies: Int
    public let cancelledReplies: Int
    public let runningRuns: Int
    public let awaitingApproval: Int
    public let awaitingInput: Int
    public let promptTokens: Int
    public let completionTokens: Int
    public let cacheReadTokens: Int
    public let llmCalls: Int
    public let unpricedCalls: Int
    public let subscriptionCalls: Int
    public let estimatedCostUsd: Double?
    public let avgResponseMs: Double?
    public let p95ResponseMs: Double?
    public let avgQueueMs: Double?
    public let avgProcessingMs: Double?
    public let avgDeliveryMs: Double?

    public var totalTokens: Int { promptTokens + completionTokens }
}

public struct ChannelMetricsBucket: Decodable, Sendable, Identifiable {
    public let bucket: String
    public let receivedMessages: Int
    public let replies: Int
    public let totalTokens: Int
    public let estimatedCostUsd: Double?
    public let unpricedCalls: Int
    public let subscriptionCalls: Int

    public var id: String { bucket }
}

public struct ChannelConversationMetrics: Decodable, Sendable, Identifiable {
    public let id: String
    public let title: String
    public let kind: String
    public let lastReceivedAt: String?
    public let lastSentAt: String?
    public let lastError: String?
    public let totals: ChannelMetricsTotals
}

public struct ChannelModelMetrics: Decodable, Sendable, Identifiable {
    public let provider: String
    public let model: String
    public let calls: Int
    public let promptTokens: Int
    public let completionTokens: Int
    public let cacheReadTokens: Int
    public let estimatedCostUsd: Double?
    public let unpricedCalls: Int
    public let subscriptionCalls: Int

    public var id: String { "\(provider)/\(model)" }
    public var totalTokens: Int { promptTokens + completionTokens }
}
