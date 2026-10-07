import Foundation

public struct WorkflowListResponse: Decodable, Sendable {
    public let items: [WorkflowSummary]
}

public struct WorkflowSummary: Decodable, Identifiable, Hashable, Sendable {
    public let workflowId: String
    public let objective: String
    public let state: String
    public let reason: String?
    public let workflowVersion: Int
    public let revisionId: String?
    public let conversationId: String?
    public let createdAt: String?
    public let updatedAt: String?

    public var id: String { workflowId }

    enum CodingKeys: String, CodingKey {
        case workflowId, objective, state, reason, workflowVersion, revisionId, conversationId, createdAt, updatedAt
    }
}

public struct WorkflowGraph: Codable, Hashable, Sendable {
    public var schemaVersion: Int
    public var objective: String
    public var criteria: [String]
    public var nodes: [WorkflowNode]
    public var maxConcurrency: Int
    public var specs: [WorkflowSpecRef]
    /// Static input for schema-version 3 graph edges from `__input`.
    public var input: JSONValue
    /// JSON Schema for the graph input value.
    public var inputSchema: JSONValue?
    /// Explicit JSON Pointer data-flow mappings used by schema-version 3.
    public var edges: [WorkflowEdge]

    public init(
        schemaVersion: Int,
        objective: String,
        criteria: [String],
        nodes: [WorkflowNode],
        maxConcurrency: Int,
        specs: [WorkflowSpecRef] = [],
        input: JSONValue = .object([:]),
        inputSchema: JSONValue? = nil,
        edges: [WorkflowEdge] = []
    ) {
        self.schemaVersion = schemaVersion
        self.objective = objective
        self.criteria = criteria
        self.nodes = nodes
        self.maxConcurrency = maxConcurrency
        self.specs = specs
        self.input = input
        self.inputSchema = inputSchema
        self.edges = edges
    }

    enum CodingKeys: String, CodingKey {
        case schemaVersion, objective, criteria, nodes, maxConcurrency, specs, input, inputSchema, edges
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        schemaVersion = try container.decode(Int.self, forKey: .schemaVersion)
        objective = try container.decode(String.self, forKey: .objective)
        criteria = try container.decode([String].self, forKey: .criteria)
        nodes = try container.decode([WorkflowNode].self, forKey: .nodes)
        maxConcurrency = try container.decode(Int.self, forKey: .maxConcurrency)
        specs = try container.decodeIfPresent([WorkflowSpecRef].self, forKey: .specs) ?? []
        input = try container.decodeIfPresent(JSONValue.self, forKey: .input) ?? .object([:])
        inputSchema = try container.decodeIfPresent(JSONValue.self, forKey: .inputSchema)
        edges = try container.decodeIfPresent([WorkflowEdge].self, forKey: .edges) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(schemaVersion, forKey: .schemaVersion)
        try container.encode(objective, forKey: .objective)
        try container.encode(criteria, forKey: .criteria)
        try container.encode(nodes, forKey: .nodes)
        try container.encode(maxConcurrency, forKey: .maxConcurrency)
        if !specs.isEmpty { try container.encode(specs, forKey: .specs) }
        if input != .object([:]) { try container.encode(input, forKey: .input) }
        try container.encodeIfPresent(inputSchema, forKey: .inputSchema)
        if !edges.isEmpty { try container.encode(edges, forKey: .edges) }
    }
}

/// A data-flow edge between graph input or a producer node and a consumer node.
public struct WorkflowEdge: Codable, Hashable, Sendable {
    public var from: String
    public var to: String
    public var mappings: [WorkflowEdgeMapping]

    public init(from: String, to: String, mappings: [WorkflowEdgeMapping] = []) {
        self.from = from
        self.to = to
        self.mappings = mappings
    }

    enum CodingKeys: String, CodingKey { case from, to, mappings }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        from = try container.decode(String.self, forKey: .from)
        to = try container.decode(String.self, forKey: .to)
        mappings = try container.decodeIfPresent([WorkflowEdgeMapping].self, forKey: .mappings) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(from, forKey: .from)
        try container.encode(to, forKey: .to)
        if !mappings.isEmpty { try container.encode(mappings, forKey: .mappings) }
    }
}

/// Copies one value from a producer JSON Pointer to a consumer JSON Pointer.
public struct WorkflowEdgeMapping: Codable, Hashable, Sendable {
    public var fromPointer: String
    public var toPointer: String

    public init(fromPointer: String, toPointer: String) {
        self.fromPointer = fromPointer
        self.toPointer = toPointer
    }

    enum CodingKeys: String, CodingKey { case fromPointer, toPointer }
}

/// An approved Spec revision a Workflow implements.
public struct WorkflowSpecRef: Codable, Hashable, Sendable {
    public var slug: String
    public var revision: Int
    public var outOfScope: [String]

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
    /// Spec criteria this node delivers, as `<slug>#AC-<n>`.
    public var covers: [String]
    /// Trusted registry key for a version 3 function node.
    public var function: String?
    /// JSON Schema applied to this node's assembled JSON input.
    public var inputSchema: JSONValue?
    /// JSON Schema applied to this node's JSON output.
    public var outputSchema: JSONValue?
    /// Static function arguments or initial agent-session input.
    public var arguments: JSONValue

    public var capabilityLabel: String {
        switch capability {
        case "function": "Function"
        case "agent_session": "Agent session"
        case "agent": "Agent"
        default: capability.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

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
        covers: [String] = [],
        function: String? = nil,
        inputSchema: JSONValue? = nil,
        outputSchema: JSONValue? = nil,
        arguments: JSONValue = .object([:])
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
        self.function = function
        self.inputSchema = inputSchema
        self.outputSchema = outputSchema
        self.arguments = arguments
    }

    enum CodingKeys: String, CodingKey {
        case id, instructions, capability, agentId, dependsOn, inputs, outputs, timeoutSeconds, maxAttempts, covers
        case function, inputSchema, outputSchema, arguments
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
        function = try container.decodeIfPresent(String.self, forKey: .function)
        inputSchema = try container.decodeIfPresent(JSONValue.self, forKey: .inputSchema)
        outputSchema = try container.decodeIfPresent(JSONValue.self, forKey: .outputSchema)
        arguments = try container.decodeIfPresent(JSONValue.self, forKey: .arguments) ?? .object([:])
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
        try container.encodeIfPresent(function, forKey: .function)
        try container.encodeIfPresent(inputSchema, forKey: .inputSchema)
        try container.encodeIfPresent(outputSchema, forKey: .outputSchema)
        if arguments != .object([:]) { try container.encode(arguments, forKey: .arguments) }
    }
}

public struct WorkflowAttempt: Decodable, Identifiable, Hashable, Sendable {
    public let attemptId: String
    public let revisionId: String?
    public let nodeId: String
    public let ordinal: Int?
    public let status: String
    public let input: JSONValue?
    public let output: String?
    public let error: String?
    public let startedAt: String?
    public let completedAt: String?
    public let traceId: String?

    public var id: String { attemptId }

    enum CodingKeys: String, CodingKey {
        case attemptId, revisionId, nodeId, ordinal, status, input, output, error, startedAt, completedAt, traceId
    }
}

public struct WorkflowDetail: Decodable, Identifiable, Sendable {
    public let workflowId: String
    public let objective: String
    public let state: String
    public let reason: String?
    public let workflowVersion: Int
    public let revisionId: String?
    public let projectId: String?
    public let conversationId: String?
    public let createdAt: String?
    public let updatedAt: String?
    public let graph: WorkflowGraph
    public let attempts: [WorkflowAttempt]
    public let availableActions: [String]
    public let verificationMethod: String?

    public var id: String { workflowId }

    enum CodingKeys: String, CodingKey {
        case workflowId, objective, state, reason, workflowVersion, revisionId, projectId, conversationId, createdAt, updatedAt
        case graph, attempts, availableActions, verificationMethod
    }

    /// The server returns the full attempt history; only attempts attached to
    /// this immutable revision describe the graph currently being inspected.
    public var currentRevisionAttempts: [WorkflowAttempt] {
        guard let revisionId else { return [] }
        return attempts.filter { $0.revisionId == revisionId }
    }

    public var summary: WorkflowSummary {
        WorkflowSummary(
            workflowId: workflowId,
            objective: objective,
            state: state,
            reason: reason,
            workflowVersion: workflowVersion,
            revisionId: revisionId,
            conversationId: conversationId,
            createdAt: createdAt,
            updatedAt: updatedAt
        )
    }
}

public struct WorkflowTemplateListResponse: Decodable, Sendable {
    public let items: [WorkflowTemplateSummary]
}

public struct WorkflowTemplateSummary: Decodable, Identifiable, Hashable, Sendable {
    public let templateId: String
    public let name: String
    public let version: Int
    public let createdAt: String?
    public let updatedAt: String?

    public var id: String { templateId }
}

public struct WorkflowTemplateDetail: Decodable, Identifiable, Sendable {
    public let templateId: String
    public let name: String
    public let version: Int
    public let currentVersion: Int
    public let graph: WorkflowGraph
    public let inputSchema: JSONValue
    public let graphDigest: String
    public let createdAt: String?
    public let updatedAt: String?

    public var id: String { templateId }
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
    public let workflowId: String

    public init?(url: URL) {
        guard url.scheme == "rushdino", url.host == "workflows" else { return nil }
        let path = Array(url.pathComponents.dropFirst())
        guard path.count == 1, let candidate = path.first, !candidate.isEmpty, candidate != "/" else { return nil }
        workflowId = candidate
    }

    public var url: URL? {
        var components = URLComponents()
        components.scheme = "rushdino"
        components.host = "workflows"
        components.path = "/\(workflowId)"
        return components.url
    }
}
