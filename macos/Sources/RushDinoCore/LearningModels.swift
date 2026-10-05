import Foundation

public enum LearningReviewScope: String, Codable, Hashable, Sendable {
    case system
    case project
}

public enum LearningFindingTarget: String, Codable, Hashable, Sendable {
    case mainInstructions = "main_instructions"
    case skill
    case knowledge
    case toolUsage = "tool_usage"
    case runtime
    case general

    public var displayTitle: String {
        switch self {
        case .mainInstructions: "Main instructions"
        case .skill: "Skill"
        case .knowledge: "Knowledge"
        case .toolUsage: "Tool usage"
        case .runtime: "Runtime"
        case .general: "General"
        }
    }

    public var supportsSharedLesson: Bool {
        switch self {
        case .mainInstructions, .skill, .knowledge, .toolUsage: true
        case .runtime, .general: false
        }
    }
}

public struct LearningReviewList: Decodable, Sendable {
    public let items: [LearningReview]
}

public struct LearningReview: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let scope: LearningReviewScope
    public let projectId: String?
    public let createdAt: String
    public let model: String?
    public let analyzedEpisodes: Int
    public let skippedEpisodes: Int
    public let rejectedFindings: Int
    public let findings: [LearningFinding]

    private enum CodingKeys: String, CodingKey {
        case id, scope, projectId, createdAt, model, analyzedEpisodes, skippedEpisodes, rejectedFindings, findings
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        scope = try container.decodeIfPresent(LearningReviewScope.self, forKey: .scope) ?? .project
        projectId = try container.decodeIfPresent(String.self, forKey: .projectId)
        createdAt = try container.decode(String.self, forKey: .createdAt)
        model = try container.decodeIfPresent(String.self, forKey: .model)
        analyzedEpisodes = try container.decode(Int.self, forKey: .analyzedEpisodes)
        skippedEpisodes = try container.decode(Int.self, forKey: .skippedEpisodes)
        rejectedFindings = try container.decode(Int.self, forKey: .rejectedFindings)
        findings = try container.decode([LearningFinding].self, forKey: .findings)
    }
}

public struct LearningFinding: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let category: String
    public let target: LearningFindingTarget
    public let targetName: String?
    public let title: String
    public let explanation: String
    public let suggestion: String
    public let occurrences: Int
    public let eligible: Bool
    public let evidence: [LearningEvidence]

    private enum CodingKeys: String, CodingKey {
        case id, category, target, targetName, title, explanation, suggestion, occurrences, eligible, evidence
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        category = try container.decode(String.self, forKey: .category)
        target = try container.decodeIfPresent(LearningFindingTarget.self, forKey: .target) ?? .general
        targetName = try container.decodeIfPresent(String.self, forKey: .targetName)
        title = try container.decode(String.self, forKey: .title)
        explanation = try container.decode(String.self, forKey: .explanation)
        suggestion = try container.decode(String.self, forKey: .suggestion)
        occurrences = try container.decode(Int.self, forKey: .occurrences)
        eligible = try container.decode(Bool.self, forKey: .eligible)
        evidence = try container.decode([LearningEvidence].self, forKey: .evidence)
    }
}

public struct LearningEvidence: Codable, Hashable, Sendable {
    public let runId: String
    public let conversationId: String
    public let epochId: String
    public let sourceId: String
    public let sourceHash: String
    public let quote: String
    public let sourceText: String
    public let sourceTruncated: Bool
    public let traceId: String?
    public let projectId: String?
    public let agentId: String?
    public let spanId: String?
    public let sourceKind: String

    private enum CodingKeys: String, CodingKey {
        case runId, conversationId, epochId, sourceId, sourceHash, quote, sourceText, sourceTruncated, traceId
        case projectId, agentId, spanId, sourceKind
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        runId = try container.decode(String.self, forKey: .runId)
        conversationId = try container.decode(String.self, forKey: .conversationId)
        epochId = try container.decode(String.self, forKey: .epochId)
        sourceId = try container.decode(String.self, forKey: .sourceId)
        sourceHash = try container.decode(String.self, forKey: .sourceHash)
        quote = try container.decode(String.self, forKey: .quote)
        sourceText = try container.decode(String.self, forKey: .sourceText)
        sourceTruncated = try container.decodeIfPresent(Bool.self, forKey: .sourceTruncated) ?? false
        traceId = try container.decodeIfPresent(String.self, forKey: .traceId)
        projectId = try container.decodeIfPresent(String.self, forKey: .projectId)
        agentId = try container.decodeIfPresent(String.self, forKey: .agentId)
        spanId = try container.decodeIfPresent(String.self, forKey: .spanId)
        sourceKind = try container.decodeIfPresent(String.self, forKey: .sourceKind) ?? "run"
    }
}

public struct LearningLessonList: Decodable, Sendable {
    public let items: [LearningLesson]
}

public struct LearningLesson: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let reviewId: String
    public let findingId: String
    public let target: LearningFindingTarget
    public let targetName: String?
    public let instruction: String
    public let active: Bool
    public let createdAt: String
    public let revokedAt: String?
}
