import Foundation

public struct ToolQualityMetrics: Decodable, Sendable {
    public let recordedCalls: Int
    public let completedCalls: Int
    public let judgedCalls: Int
    public let repeatedCalls: Int
    public let likelyIrrelevant: Int
    public let likelyArgumentMismatch: Int
    public let likelyUnhelpful: Int
    public let technicalFailures: [LabelCount]
    public let judgeStatuses: [LabelCount]
    public let byTool: [ToolQualityGroup]
    public let bySource: [ToolQualityGroup]
    public let byAgent: [ToolQualityGroup]
    public let recentCalls: [ToolCallQuality]
}

public struct ToolQualityGroup: Decodable, Sendable, Identifiable {
    public let label: String
    public let calls: Int
    public let errors: Int
    public let blocked: Int
    public let judged: Int
    public let avgRelevance: Double?
    public let avgArgumentsAlignment: Double?
    public let avgUsefulness: Double?
    public let likelyIrrelevant: Int
    public let likelyArgumentMismatch: Int
    public let likelyUnhelpful: Int
    public var id: String { label }
}

public struct ToolCallQuality: Decodable, Sendable, Identifiable {
    public let id: String
    public let toolCallId: String
    public let traceId: String?
    public let spanId: String?
    public let agentId: String
    public let provider: String
    public let model: String
    public let selectionSource: String
    public let toolName: String
    public let status: String
    public let failureKind: String?
    public let failureCode: String?
    public let durationMs: Int?
    public let repeatCount: Int
    public let taskExcerpt: String
    public let argumentsExcerpt: String
    public let resultExcerpt: String?
    public let judgeStatus: String
    public let relevance: Double?
    public let argumentsAlignment: Double?
    public let usefulness: Double?
    public let judgeModel: String?
    public let rubricVersion: Int?
    public let createdAt: String
}
