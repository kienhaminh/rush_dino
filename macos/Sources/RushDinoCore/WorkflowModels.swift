import Foundation

public struct WorkflowListResponse: Decodable, Sendable {
    public let items: [WorkflowSummary]
}

public struct WorkflowSummary: Decodable, Identifiable, Hashable, Sendable {
    public let workId: String
    public let objective: String
    public let state: String
    public let reason: String?
    public let workVersion: Int
    public let revisionId: String?
    public let conversationId: String?
    public let createdAt: String?
    public let updatedAt: String?

    public var id: String { workId }

    enum CodingKeys: String, CodingKey {
        case workId, objective, state, reason, workVersion, revisionId, conversationId, createdAt, updatedAt
    }
}

public struct WorkflowGraph: Codable, Hashable, Sendable {
    public var schemaVersion: Int
    public var objective: String
    public var criteria: [String]
    public var nodes: [WorkflowNode]
    public var maxConcurrency: Int

    public init(schemaVersion: Int, objective: String, criteria: [String], nodes: [WorkflowNode], maxConcurrency: Int) {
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

public struct WorkflowNode: Codable, Identifiable, Hashable, Sendable {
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

public struct WorkflowAttempt: Decodable, Identifiable, Hashable, Sendable {
    public let attemptId: String
    public let revisionId: String?
    public let nodeId: String
    public let ordinal: Int?
    public let status: String
    public let output: String?
    public let error: String?
    public let startedAt: String?
    public let completedAt: String?

    public var id: String { attemptId }

    enum CodingKeys: String, CodingKey {
        case attemptId, revisionId, nodeId, ordinal, status, output, error, startedAt, completedAt
    }
}

/// Delivery status for a workflow result message. The server retries pending
/// sends separately; the desktop only reports observed status and errors.
public struct WorkflowDelivery: Decodable, Identifiable, Hashable, Sendable {
    public let messageId: String
    public let channel: String?
    public let status: String
    public let error: String?
    public let createdAt: String?

    public var id: String { "\(messageId):\(channel ?? "unknown"):\(createdAt ?? "")" }

    enum CodingKeys: String, CodingKey {
        case messageId, channel, status, error, createdAt
    }
}

public struct WorkflowDetail: Decodable, Identifiable, Sendable {
    public let workId: String
    public let objective: String
    public let state: String
    public let reason: String?
    public let workVersion: Int
    public let revisionId: String?
    public let conversationId: String?
    public let createdAt: String?
    public let updatedAt: String?
    public let graph: WorkflowGraph
    public let attempts: [WorkflowAttempt]
    public let deliveries: [WorkflowDelivery]?
    public let availableActions: [String]
    public let verificationMethod: String?

    public var id: String { workId }

    enum CodingKeys: String, CodingKey {
        case workId, objective, state, reason, workVersion, revisionId, conversationId, createdAt, updatedAt
        case graph, attempts, deliveries, availableActions, verificationMethod
    }

    /// The server returns the full attempt history; only attempts attached to
    /// this immutable revision describe the graph currently being inspected.
    public var currentRevisionAttempts: [WorkflowAttempt] {
        guard let revisionId else { return [] }
        return attempts.filter { $0.revisionId == revisionId }
    }

    public var summary: WorkflowSummary {
        WorkflowSummary(
            workId: workId,
            objective: objective,
            state: state,
            reason: reason,
            workVersion: workVersion,
            revisionId: revisionId,
            conversationId: conversationId,
            createdAt: createdAt,
            updatedAt: updatedAt
        )
    }
}

public struct WorkflowCommandRequest: Encodable, Sendable {
    public let action: String
    public let commandId: String
    public let expectedVersion: Int
    public let graph: WorkflowGraph?

    public init(action: String, commandId: String = UUID().uuidString, expectedVersion: Int, graph: WorkflowGraph? = nil) {
        self.action = action
        self.commandId = commandId
        self.expectedVersion = expectedVersion
        self.graph = graph
    }

    enum CodingKeys: String, CodingKey {
        case action, commandId, expectedVersion, graph
    }
}

public struct WorkflowLink: Hashable, Sendable {
    public let workId: String

    public init?(url: URL) {
        guard url.scheme == "rushdino", url.host == "workflows" else { return nil }
        let path = Array(url.pathComponents.dropFirst())
        guard path.count == 1, let candidate = path.first, !candidate.isEmpty, candidate != "/" else { return nil }
        workId = candidate
    }

    public var url: URL? {
        var components = URLComponents()
        components.scheme = "rushdino"
        components.host = "workflows"
        components.path = "/\(workId)"
        return components.url
    }
}
