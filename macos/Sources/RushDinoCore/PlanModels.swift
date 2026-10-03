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
    public var specs: [PlanSpecRef]

    public init(
        schemaVersion: Int,
        objective: String,
        criteria: [String],
        nodes: [PlanNode],
        maxConcurrency: Int,
        specs: [PlanSpecRef] = []
    ) {
        self.schemaVersion = schemaVersion
        self.objective = objective
        self.criteria = criteria
        self.nodes = nodes
        self.maxConcurrency = maxConcurrency
        self.specs = specs
    }

    enum CodingKeys: String, CodingKey {
        case schemaVersion, objective, criteria, nodes, maxConcurrency, specs
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        schemaVersion = try container.decode(Int.self, forKey: .schemaVersion)
        objective = try container.decode(String.self, forKey: .objective)
        criteria = try container.decode([String].self, forKey: .criteria)
        nodes = try container.decode([PlanNode].self, forKey: .nodes)
        maxConcurrency = try container.decode(Int.self, forKey: .maxConcurrency)
        specs = try container.decodeIfPresent([PlanSpecRef].self, forKey: .specs) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(schemaVersion, forKey: .schemaVersion)
        try container.encode(objective, forKey: .objective)
        try container.encode(criteria, forKey: .criteria)
        try container.encode(nodes, forKey: .nodes)
        try container.encode(maxConcurrency, forKey: .maxConcurrency)
        if !specs.isEmpty { try container.encode(specs, forKey: .specs) }
    }
}

/// An approved Spec revision a Plan implements.
public struct PlanSpecRef: Codable, Hashable, Sendable {
    public var slug: String
    public var revision: Int
    public var outOfScope: [String]

    public init(slug: String, revision: Int, outOfScope: [String] = []) {
        self.slug = slug
        self.revision = revision
        self.outOfScope = outOfScope
    }

    enum CodingKeys: String, CodingKey {
        case slug, revision, outOfScope
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        slug = try container.decode(String.self, forKey: .slug)
        revision = try container.decode(Int.self, forKey: .revision)
        outOfScope = try container.decodeIfPresent([String].self, forKey: .outOfScope) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(slug, forKey: .slug)
        try container.encode(revision, forKey: .revision)
        if !outOfScope.isEmpty { try container.encode(outOfScope, forKey: .outOfScope) }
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
    /// Spec criteria this node delivers, as `<slug>#AC-<n>`.
    public var covers: [String]

    public init(
        id: String,
        instructions: String,
        capability: String,
        agentId: String?,
        dependsOn: [String],
        inputs: [String],
        outputs: [String],
        timeoutSeconds: Int,
        maxAttempts: Int,
        covers: [String] = []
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
        self.covers = covers
    }

    enum CodingKeys: String, CodingKey {
        case id, instructions, capability, agentId, dependsOn, inputs, outputs, timeoutSeconds, maxAttempts, covers
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        instructions = try container.decode(String.self, forKey: .instructions)
        capability = try container.decode(String.self, forKey: .capability)
        agentId = try container.decodeIfPresent(String.self, forKey: .agentId)
        dependsOn = try container.decode([String].self, forKey: .dependsOn)
        inputs = try container.decode([String].self, forKey: .inputs)
        outputs = try container.decode([String].self, forKey: .outputs)
        timeoutSeconds = try container.decode(Int.self, forKey: .timeoutSeconds)
        maxAttempts = try container.decode(Int.self, forKey: .maxAttempts)
        covers = try container.decodeIfPresent([String].self, forKey: .covers) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(instructions, forKey: .instructions)
        try container.encode(capability, forKey: .capability)
        try container.encodeIfPresent(agentId, forKey: .agentId)
        try container.encode(dependsOn, forKey: .dependsOn)
        try container.encode(inputs, forKey: .inputs)
        try container.encode(outputs, forKey: .outputs)
        try container.encode(timeoutSeconds, forKey: .timeoutSeconds)
        try container.encode(maxAttempts, forKey: .maxAttempts)
        if !covers.isEmpty { try container.encode(covers, forKey: .covers) }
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
