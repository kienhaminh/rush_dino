import Foundation

public struct PlanListResponse: Decodable, Sendable {
    public let items: [PlanSummary]
}

public struct PlanSummary: Decodable, Identifiable, Hashable, Sendable {
    public let planId: String
    public let objective: String
    public let state: String
    public let reason: String?
    public let planVersion: Int
    public let revisionId: String?
    public let conversationId: String?
    public let createdAt: String?
    public let updatedAt: String?

    public var id: String { planId }

    enum CodingKeys: String, CodingKey {
        case planId, objective, state, reason, planVersion, revisionId, conversationId, createdAt, updatedAt
    }
}

public struct PlanGraph: Codable, Hashable, Sendable {
    public var schemaVersion: Int
    public var objective: String
    public var criteria: [String]
    public var nodes: [PlanNode]
    public var maxConcurrency: Int

    public init(schemaVersion: Int, objective: String, criteria: [String], nodes: [PlanNode], maxConcurrency: Int) {
        self.schemaVersion = schemaVersion
        self.objective = objective
        self.criteria = criteria
        self.nodes = nodes
        self.maxConcurrency = maxConcurrency
    }

    enum CodingKeys: String, CodingKey {
        case schemaVersion, objective, criteria, nodes, maxConcurrency
    }
}

public struct PlanNode: Codable, Identifiable, Hashable, Sendable {
    public var id: String
    public var instructions: String
    public var capability: String
    public var agentId: String?
    public var dependsOn: [String]
    public var inputs: [String]
    public var outputs: [String]
    public var timeoutSeconds: Int
    public var maxAttempts: Int

    public init(
        id: String,
        instructions: String,
        capability: String,
        agentId: String?,
        dependsOn: [String],
        inputs: [String],
        outputs: [String],
        timeoutSeconds: Int,
        maxAttempts: Int
    ) {
        self.id = id
        self.instructions = instructions
        self.capability = capability
        self.agentId = agentId
        self.dependsOn = dependsOn
        self.inputs = inputs
        self.outputs = outputs
        self.timeoutSeconds = timeoutSeconds
        self.maxAttempts = maxAttempts
    }

    enum CodingKeys: String, CodingKey {
        case id, instructions, capability, agentId, dependsOn, inputs, outputs, timeoutSeconds, maxAttempts
    }
}

public struct PlanAttempt: Decodable, Identifiable, Hashable, Sendable {
    public let attemptId: String
    public let revisionId: String?
    public let nodeId: String
    public let ordinal: Int?
    public let status: String
    public let output: String?
    public let error: String?
    public let startedAt: String?
    public let completedAt: String?
    public let traceId: String?

    public var id: String { attemptId }

    enum CodingKeys: String, CodingKey {
        case attemptId, revisionId, nodeId, ordinal, status, output, error, startedAt, completedAt, traceId
    }
}

public struct PlanDetail: Decodable, Identifiable, Sendable {
    public let planId: String
    public let objective: String
    public let state: String
    public let reason: String?
    public let planVersion: Int
    public let revisionId: String?
    public let conversationId: String?
    public let createdAt: String?
    public let updatedAt: String?
    public let graph: PlanGraph
    public let attempts: [PlanAttempt]
    public let availableActions: [String]
    public let verificationMethod: String?

    public var id: String { planId }

    enum CodingKeys: String, CodingKey {
        case planId, objective, state, reason, planVersion, revisionId, conversationId, createdAt, updatedAt
        case graph, attempts, availableActions, verificationMethod
    }

    /// The server returns the full attempt history; only attempts attached to
    /// this immutable revision describe the graph currently being inspected.
    public var currentRevisionAttempts: [PlanAttempt] {
        guard let revisionId else { return [] }
        return attempts.filter { $0.revisionId == revisionId }
    }

    public var summary: PlanSummary {
        PlanSummary(
            planId: planId,
            objective: objective,
            state: state,
            reason: reason,
            planVersion: planVersion,
            revisionId: revisionId,
            conversationId: conversationId,
            createdAt: createdAt,
            updatedAt: updatedAt
        )
    }
}

public struct PlanCommandRequest: Encodable, Sendable {
    public let action: String
    public let commandId: String
    public let expectedVersion: Int
    public let graph: PlanGraph?

    public init(action: String, commandId: String = UUID().uuidString, expectedVersion: Int, graph: PlanGraph? = nil) {
        self.action = action
        self.commandId = commandId
        self.expectedVersion = expectedVersion
        self.graph = graph
    }

    enum CodingKeys: String, CodingKey {
        case action, commandId, expectedVersion, graph
    }
}

public struct PlanLink: Hashable, Sendable {
    public let planId: String

    public init?(url: URL) {
        guard url.scheme == "rushdino", ["plans", "workflows"].contains(url.host ?? "") else { return nil }
        let path = Array(url.pathComponents.dropFirst())
        guard path.count == 1, let candidate = path.first, !candidate.isEmpty, candidate != "/" else { return nil }
        planId = candidate
    }

    public var url: URL? {
        var components = URLComponents()
        components.scheme = "rushdino"
        components.host = "plans"
        components.path = "/\(planId)"
        return components.url
    }
}
