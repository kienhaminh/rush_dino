import Foundation

public enum TraceSpanKind: Hashable, Sendable, Decodable {
    case request, workflowRun, nodeAttempt, delegation, agentRun, llmCall, toolCall, control
    case command, script, process, verification
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue {
        case "request": self = .request
        case "workflow_run": self = .workflowRun
        case "node_attempt": self = .nodeAttempt
        case "delegation": self = .delegation
        // Spans recorded before ADR 0056 carry the old kind name.
        case "agent_run", "coding_agent_run": self = .agentRun
        case "llm_call": self = .llmCall
        case "tool_call": self = .toolCall
        case "control": self = .control
        case "command": self = .command
        case "script": self = .script
        case "process": self = .process
        case "verification": self = .verification
        default: self = .unknown(rawValue)
        }
    }

    public init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }

    public var rawValue: String {
        switch self {
        case .request: "request"
        case .workflowRun: "workflow_run"
        case .nodeAttempt: "node_attempt"
        case .delegation: "delegation"
        case .agentRun: "agent_run"
        case .llmCall: "llm_call"
        case .toolCall: "tool_call"
        case .control: "control"
        case .command: "command"
        case .script: "script"
        case .process: "process"
        case .verification: "verification"
        case .unknown(let raw): raw
        }
    }

    public var label: String {
        switch self {
        case .request: "Request"
        case .workflowRun: "Workflow run"
        case .nodeAttempt: "Node attempt"
        case .delegation: "Delegation"
        case .agentRun: "Agent run"
        case .llmCall: "LLM call"
        case .toolCall: "Tool call"
        case .control: "Control"
        case .command: "Command"
        case .script: "Script"
        case .process: "Process"
        case .verification: "Verification"
        case .unknown(let raw): raw.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

public enum TraceStatus: Hashable, Sendable, Decodable {
    case running, ok, error
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue {
        case "running": self = .running
        case "ok": self = .ok
        case "error": self = .error
        default: self = .unknown(rawValue)
        }
    }

    public init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }

    public var rawValue: String {
        switch self {
        case .running: "running"
        case .ok: "ok"
        case .error: "error"
        case .unknown(let raw): raw
        }
    }
}

public enum TraceFailureClass: Hashable, Sendable, Decodable {
    case toolError, timeout, providerError, budgetExceeded, loopStall, retriesExhausted, cancelled, killed
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue {
        case "tool_error": self = .toolError
        case "timeout": self = .timeout
        case "provider_error": self = .providerError
        case "budget_exceeded": self = .budgetExceeded
        case "loop_stall": self = .loopStall
        case "retries_exhausted": self = .retriesExhausted
        case "cancelled": self = .cancelled
        case "killed": self = .killed
        default: self = .unknown(rawValue)
        }
    }

    public init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }

    public var rawValue: String {
        switch self {
        case .toolError: "tool_error"
        case .timeout: "timeout"
        case .providerError: "provider_error"
        case .budgetExceeded: "budget_exceeded"
        case .loopStall: "loop_stall"
        case .retriesExhausted: "retries_exhausted"
        case .cancelled: "cancelled"
        case .killed: "killed"
        case .unknown(let raw): raw
        }
    }

    public var label: String {
        switch self {
        case .toolError: "Tool error"
        case .timeout: "Timeout"
        case .providerError: "Provider error"
        case .budgetExceeded: "Budget exceeded"
        case .loopStall: "Loop / stall"
        case .retriesExhausted: "Retries exhausted"
        case .cancelled: "Cancelled"
        case .killed: "Killed"
        case .unknown(let raw): raw.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

public struct TraceSpan: Decodable, Identifiable, Hashable, Sendable {
    public let spanId: String
    public let traceId: String
    public let parentSpanId: String?
    public let kind: TraceSpanKind
    public let name: String
    public let status: TraceStatus
    public let conversationId: String?
    public let workflowId: String?
    public let nodeAttemptId: String?
    public let cronJobId: String?
    public let projectId: String?
    public let agentId: String?
    public let epochId: String?
    public let failureClass: TraceFailureClass?
    public let attributes: JSONValue?
    public let retentionPin: Bool
    public let provider: String?
    public let model: String?
    public let authMethod: String?
    public let promptTokens: Int?
    public let completionTokens: Int?
    public let cacheReadTokens: Int?
    public let cacheWriteTokens: Int?
    public let costMicroUsd: Int?
    public let durationMs: Int?
    public let inputExcerpt: String?
    public let outputExcerpt: String?
    public let startedAt: String
    public let endedAt: String?

    public var id: String { spanId }

    enum CodingKeys: String, CodingKey {
        case spanId, traceId, parentSpanId, kind, name, status, conversationId, workflowId, nodeAttemptId
        case cronJobId, projectId, agentId, epochId, failureClass, attributes, retentionPin, provider
        case model, authMethod, promptTokens, completionTokens, cacheReadTokens, cacheWriteTokens
        case costMicroUsd, durationMs, inputExcerpt, outputExcerpt, startedAt, endedAt
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        spanId = try c.decode(String.self, forKey: .spanId)
        traceId = try c.decode(String.self, forKey: .traceId)
        parentSpanId = try c.decodeIfPresent(String.self, forKey: .parentSpanId)
        kind = try c.decode(TraceSpanKind.self, forKey: .kind)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? kind.rawValue
        status = try c.decode(TraceStatus.self, forKey: .status)
        conversationId = try c.decodeIfPresent(String.self, forKey: .conversationId)
        workflowId = try c.decodeIfPresent(String.self, forKey: .workflowId)
        nodeAttemptId = try c.decodeIfPresent(String.self, forKey: .nodeAttemptId)
        cronJobId = try c.decodeIfPresent(String.self, forKey: .cronJobId)
        projectId = try c.decodeIfPresent(String.self, forKey: .projectId)
        agentId = try c.decodeIfPresent(String.self, forKey: .agentId)
        epochId = try c.decodeIfPresent(String.self, forKey: .epochId)
        failureClass = try c.decodeIfPresent(TraceFailureClass.self, forKey: .failureClass)
        let attributes = try c.decodeIfPresent(JSONValue.self, forKey: .attributes)
        self.attributes = attributes == .null ? nil : attributes
        retentionPin = try c.decodeIfPresent(Bool.self, forKey: .retentionPin) ?? false
        provider = try c.decodeIfPresent(String.self, forKey: .provider)
        model = try c.decodeIfPresent(String.self, forKey: .model)
        authMethod = try c.decodeIfPresent(String.self, forKey: .authMethod)
        promptTokens = try c.decodeIfPresent(Int.self, forKey: .promptTokens)
        completionTokens = try c.decodeIfPresent(Int.self, forKey: .completionTokens)
        cacheReadTokens = try c.decodeIfPresent(Int.self, forKey: .cacheReadTokens)
        cacheWriteTokens = try c.decodeIfPresent(Int.self, forKey: .cacheWriteTokens)
        costMicroUsd = try c.decodeIfPresent(Int.self, forKey: .costMicroUsd)
        durationMs = try c.decodeIfPresent(Int.self, forKey: .durationMs)
        inputExcerpt = try c.decodeIfPresent(String.self, forKey: .inputExcerpt)
        outputExcerpt = try c.decodeIfPresent(String.self, forKey: .outputExcerpt)
        startedAt = try c.decode(String.self, forKey: .startedAt)
        endedAt = try c.decodeIfPresent(String.self, forKey: .endedAt)
    }

    public var causedBySpanID: String? { attributes?["causedBySpanId"]?.stringValue }
}

public struct TraceNode: Decodable, Identifiable, Hashable, Sendable {
    public let span: TraceSpan
    public let children: [TraceNode]

    public var id: String { span.spanId }

    public init(span: TraceSpan, children: [TraceNode]) {
        self.span = span
        self.children = children
    }

    /// `nil` for leaves so `OutlineGroup` draws no disclosure arrow.
    public var outlineChildren: [TraceNode]? { children.isEmpty ? nil : children }

    func find(_ spanID: String) -> TraceNode? {
        if span.spanId == spanID { return self }
        for child in children {
            if let found = child.find(spanID) { return found }
        }
        return nil
    }

    /// The chain of failing spans below this one, led by `causedBySpanId`.
    func failingDescendants() -> [String] {
        let next = span.causedBySpanID.flatMap { id in children.first { $0.span.spanId == id } }
            ?? children.first { $0.span.status == .error }
        guard let next else { return [] }
        return [next.span.spanId] + next.failingDescendants()
    }
}

public struct TraceDetail: Decodable, Sendable {
    public let traceId: String
    public let root: TraceNode?
    public let spans: [TraceSpan]

    /// Span ids from the failed root down to the root-cause span; empty when the root did not fail.
    public var failurePath: [String] {
        guard let root, root.span.status == .error else { return [] }
        return [root.span.spanId] + root.failingDescendants()
    }

    public var rootCauseSpanID: String? {
        let path = failurePath
        return path.count > 1 ? path.last : nil
    }

    public func node(id: String) -> TraceNode? { root?.find(id) }
}

public struct TraceRoot: Decodable, Identifiable, Hashable, Sendable {
    public let traceId: String
    public let rootSpanId: String
    public let kind: TraceSpanKind
    public let name: String
    public let status: TraceStatus
    public let failureClass: TraceFailureClass?
    public let cronJobId: String?
    public let conversationId: String?
    public let workflowId: String?
    public let agentId: String?
    public let provider: String?
    public let model: String?
    public let promptTokens: Int
    public let completionTokens: Int
    public let cacheReadTokens: Int
    public let cacheWriteTokens: Int
    public let costMicroUsd: Int
    public let durationMs: Int?
    public let startedAt: String
    public let endedAt: String?
    public let spanCount: Int

    public var id: String { traceId }
}

public struct TraceListResponse: Decodable, Sendable {
    public let items: [TraceRoot]
    public let total: Int
    public let limit: Int
    public let offset: Int
}

/// Filters for `GET /api/traces`; they match the trace's root span.
public struct TraceQuery: Hashable, Sendable {
    public var status: TraceStatus?
    public var conversationId: String?
    public var workflowId: String?
    public var agentId: String?
    public var cronJobId: String?
    public var from: Date?
    public var to: Date?
    public var limit: Int
    public var offset: Int

    public init(
        status: TraceStatus? = nil,
        conversationId: String? = nil,
        workflowId: String? = nil,
        agentId: String? = nil,
        cronJobId: String? = nil,
        from: Date? = nil,
        to: Date? = nil,
        limit: Int = 50,
        offset: Int = 0
    ) {
        self.status = status
        self.conversationId = conversationId
        self.workflowId = workflowId
        self.agentId = agentId
        self.cronJobId = cronJobId
        self.from = from
        self.to = to
        self.limit = limit
        self.offset = offset
    }

    public var path: String {
        let items: [(String, String?)] = [
            ("status", status?.rawValue),
            ("conversationId", conversationId),
            ("workflowId", workflowId),
            ("agentId", agentId),
            ("cronJobId", cronJobId),
            ("from", from?.ISO8601Format()),
            ("to", to?.ISO8601Format()),
            ("limit", String(limit)),
            ("offset", offset > 0 ? String(offset) : nil),
        ]
        let query = items.compactMap { key, value in
            value.map { "\(key)=\(APIClient.pathSegment($0))" }
        }
        return "/api/traces?" + query.joined(separator: "&")
    }
}
