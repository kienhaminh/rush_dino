import Foundation

public enum ChatRole: String, Codable, Sendable {
    case system, user, assistant, tool
}

public struct ChatMessage: Codable, Identifiable, Hashable, Sendable {
    public var id: String
    public var role: ChatRole
    public var content: String
    public var createdAt: String?
    public var projectId: String?
    /// Calls an assistant message asked for; their results follow as tool messages.
    public var toolCalls: [ToolCallInfo]?
    /// Set on tool messages streamed live over the socket.
    public var liveStep: ToolStep?
    public var traceId: String?

    public init(
        role: ChatRole,
        content: String,
        id: String = UUID().uuidString,
        createdAt: String? = nil,
        projectId: String? = nil,
        liveStep: ToolStep? = nil
    ) {
        self.id = id
        self.role = role
        self.content = content
        self.createdAt = createdAt
        self.projectId = projectId
        self.liveStep = liveStep
    }

    enum CodingKeys: String, CodingKey {
        case id, role, content
        case createdAt = "created_at"
        case projectId
        case toolCalls = "tool_calls"
        case traceId
    }

    private enum ServerKeys: String, CodingKey {
        case richContent = "rich_content"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        // Server-loaded messages may arrive without ids; views key off them.
        let id = try container.decodeIfPresent(String.self, forKey: .id) ?? ""
        self.id = id.isEmpty ? UUID().uuidString : id
        role = try container.decode(ChatRole.self, forKey: .role)
        let server = try decoder.container(keyedBy: ServerKeys.self)
        let rich = try? server.decodeIfPresent(JSONValue.self, forKey: .richContent)
        content = try RichContent.markdown(of: rich ?? nil)
            ?? container.decodeIfPresent(String.self, forKey: .content) ?? ""
        createdAt = try container.decodeIfPresent(String.self, forKey: .createdAt)
        projectId = try container.decodeIfPresent(String.self, forKey: .projectId)
        toolCalls = try? container.decodeIfPresent([ToolCallInfo].self, forKey: .toolCalls)
        traceId = try container.decodeIfPresent(String.self, forKey: .traceId)
    }
}

public struct ToolCallInfo: Codable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let arguments: JSONValue?
}

public struct ConversationDetail: Decodable, Sendable {
    public let id: String
    public let messages: [ChatMessage]
    /// Input requests still waiting on an answer, e.g. after the socket that
    /// first received them closed.
    public let pendingInputRequests: [InputRequest]?
    public let latestMetrics: ConversationMetrics?
    /// Nil until the first turn binds an Epoch.
    public let epochId: String?
    /// Skills, memory, agents, preferences, or tools differ from the bound Epoch.
    public let pendingChanges: Bool?
}

/// Token usage of the conversation's last recorded turn.
public struct ConversationMetrics: Decodable, Equatable, Sendable {
    public let model: String
    public let promptTokens: Int
    public let completionTokens: Int
    /// `nil` when the provider does not report prompt caching.
    public let cacheReadTokens: Int?
    public let cacheWriteTokens: Int?
    /// Prompt plus completion of the turn's last provider call.
    public let contextTokens: Int?
    public let limitTokens: Int?

    public var cacheHitRatio: Double? {
        guard let cacheReadTokens, promptTokens > 0 else { return nil }
        return Double(cacheReadTokens) / Double(promptTokens)
    }

    public var contextFraction: Double? {
        guard let contextTokens, let limitTokens, limitTokens > 0 else { return nil }
        return min(Double(contextTokens) / Double(limitTokens), 1)
    }
}

/// A conversation the signed-in desktop operator may select.
public struct ConversationSummary: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let title: String?
    public let ownerID: String?
    public let source: String
    public let kind: String
    public let createdAt: String?
    public let updatedAt: String?
    /// The project this conversation is bound to; nil for unbound history.
    public let projectID: String?

    public var displayTitle: String {
        if let title, !title.isEmpty { return title }
        return source.capitalized
    }

    enum CodingKeys: String, CodingKey {
        case id, title, source, kind, createdAt, updatedAt
        case ownerID = "ownerId"
        case projectID = "projectId"
        // Accept the first snake_case development responses as well as the
        // canonical camelCase API contract.
        case ownerIDSnake = "owner_id"
        case createdAtSnake = "created_at"
        case updatedAtSnake = "updated_at"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        title = try container.decodeIfPresent(String.self, forKey: .title)
        source = try container.decode(String.self, forKey: .source)
        kind = try container.decode(String.self, forKey: .kind)
        ownerID = try container.decodeIfPresent(String.self, forKey: .ownerID)
            ?? container.decodeIfPresent(String.self, forKey: .ownerIDSnake)
        createdAt = try container.decodeIfPresent(String.self, forKey: .createdAt)
            ?? container.decodeIfPresent(String.self, forKey: .createdAtSnake)
        updatedAt = try container.decodeIfPresent(String.self, forKey: .updatedAt)
            ?? container.decodeIfPresent(String.self, forKey: .updatedAtSnake)
        projectID = try container.decodeIfPresent(String.self, forKey: .projectID)
    }
}

public struct ConversationListResponse: Decodable, Sendable {
    public let items: [ConversationSummary]
}

/// Resolves the operator's saved conversation against the conversations the
/// backend says are available, while keeping the stable desktop default.
public enum ConversationSelection {
    public static let desktopDefaultID = "desktop"

    public static func resolve(persistedID: String?, available: [ConversationSummary]) -> String {
        if let persistedID, available.contains(where: { $0.id == persistedID }) {
            return persistedID
        }
        guard !available.isEmpty else {
            return persistedID ?? desktopDefaultID
        }
        return available.first(where: { $0.id == desktopDefaultID })?.id ?? desktopDefaultID
    }
}

public struct HealthResponse: Decodable, Sendable {
    public let status: String
    public let provider: String?
}

/// A pending approval from `GET /api/approvals`, across every conversation
/// and channel. Resolved through `POST /api/approval/:id` with its session.
public struct ApprovalQueueItem: Decodable, Identifiable, Hashable, Sendable {
    public let requestId: String
    public let sessionId: String
    public let conversationId: String
    public let runId: String?
    public let tool: String
    public let args: JSONValue?
    public var id: String { requestId }
}

/// A pending tool approval requested by the agent.
public struct PendingApproval: Identifiable, Hashable, Sendable {
    public let requestId: String
    public let tool: String
    public let arguments: JSONValue
    public var id: String { requestId }
}

// MARK: - Structured input requests

public enum InputFieldType: String, Decodable, Sendable {
    case text, textarea, select, multiselect, boolean, number
}

public struct InputFieldOption: Decodable, Hashable, Sendable {
    public let label: String
    public let value: String
}

public struct InputFieldSpec: Decodable, Identifiable, Hashable, Sendable {
    public let name: String
    public let label: String
    public let description: String?
    public let type: InputFieldType
    public let required: Bool
    public let placeholder: String?
    public let defaultValue: JSONValue?
    public let options: [InputFieldOption]
    public let secret: Bool
    public var id: String { name }

    enum CodingKeys: String, CodingKey {
        case name, label, description, type, required, placeholder, defaultValue, options, secret
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decode(String.self, forKey: .name)
        label = try container.decode(String.self, forKey: .label)
        description = try container.decodeIfPresent(String.self, forKey: .description)
        type = try container.decode(InputFieldType.self, forKey: .type)
        required = try container.decodeIfPresent(Bool.self, forKey: .required) ?? false
        placeholder = try container.decodeIfPresent(String.self, forKey: .placeholder)
        defaultValue = try container.decodeIfPresent(JSONValue.self, forKey: .defaultValue)
        options = try container.decodeIfPresent([InputFieldOption].self, forKey: .options) ?? []
        secret = try container.decodeIfPresent(Bool.self, forKey: .secret) ?? false
    }
}

public struct InputRequestSpec: Decodable, Hashable, Sendable {
    public let title: String
    public let description: String?
    public let submitLabel: String?
    public let cancelLabel: String?
    public let fields: [InputFieldSpec]
}

public struct InputRequest: Decodable, Identifiable, Hashable, Sendable {
    public let requestId: String
    public let conversationId: String?
    public let spec: InputRequestSpec
    public var id: String { requestId }

    /// Socket frames use snake_case; REST payloads use camelCase.
    enum CodingKeys: String, CodingKey {
        case requestId = "request_id"
        case conversationId = "conversation_id"
        case requestIdCamel = "requestId"
        case conversationIdCamel = "conversationId"
        case payload
    }

    struct Payload: Decodable { let spec: InputRequestSpec }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        requestId = try container.decodeIfPresent(String.self, forKey: .requestId)
            ?? container.decode(String.self, forKey: .requestIdCamel)
        conversationId = try container.decodeIfPresent(String.self, forKey: .conversationId)
            ?? container.decodeIfPresent(String.self, forKey: .conversationIdCamel)
        spec = try container.decode(Payload.self, forKey: .payload).spec
    }
}

// MARK: - Navigation

/// Sidebar navigation destinations (workspace sections).
public enum Destination: String, CaseIterable, Hashable, Sendable {
    case chat, search, automations, agents, skills, sessions, plans, brain, approvals, learning, experiments, machine

    /// Sections listed under the chat row, in sidebar order.
    public static let sections: [Destination] = [.plans] + workspaceSections

    /// Sections under the sidebar's Workspace heading.
    public static let workspaceSections: [Destination] = [
        .automations, .agents, .skills, .brain, .learning, .experiments, .machine,
    ]

    public var title: String {
        switch self {
        case .chat: "Chat"
        case .search: "Search"
        case .automations: "Automations"
        case .agents: "Agents"
        case .skills: "Skills"
        case .sessions: "Agent Sessions"
        case .plans: "Plans"
        case .brain: "Brain"
        case .approvals: "Approvals"
        case .learning: "Learning"
        case .experiments: "Experiments"
        case .machine: "Machine"
        }
    }

    /// SF Symbol shown in the sidebar.
    public var symbol: String {
        switch self {
        case .chat: "bubble.left"
        case .search: "magnifyingglass"
        case .automations: "clock"
        case .agents: "person.2"
        case .skills: "curlybraces"
        case .sessions: "tray"
        case .plans: "arrow.triangle.branch"
        case .brain: "brain"
        case .approvals: "checkmark.shield"
        case .learning: "sparkles"
        case .experiments: "flask"
        case .machine: "desktopcomputer"
        }
    }

    /// REST path used to load the section's resource list, if any.
    public var apiPath: String? {
        switch self {
        case .agents: "/api/agents"
        case .sessions: "/api/agent-sessions"
        case .plans: "/api/plans"
        case .skills, .brain, .learning, .experiments, .machine: nil
        case .approvals: "/api/approvals"
        case .automations: "/api/cron"
        case .chat, .search: nil
        }
    }
}
