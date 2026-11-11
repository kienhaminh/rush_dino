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
    /// Typed interactive document delivered with this assistant reply.
    public var panel: PanelDocument?

    public init(
        role: ChatRole,
        content: String,
        id: String = UUID().uuidString,
        createdAt: String? = nil,
        projectId: String? = nil,
        liveStep: ToolStep? = nil,
        panel: PanelDocument? = nil
    ) {
        self.id = id
        self.role = role
        self.content = content
        self.createdAt = createdAt
        self.projectId = projectId
        self.liveStep = liveStep
        self.panel = panel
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
        case messageID = "message_id"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        // Server-loaded messages may arrive without ids; views key off them.
        let server = try decoder.container(keyedBy: ServerKeys.self)
        let id = try container.decodeIfPresent(String.self, forKey: .id)
            ?? server.decodeIfPresent(String.self, forKey: .messageID)
            ?? ""
        self.id = id.isEmpty ? UUID().uuidString : id
        role = try container.decode(ChatRole.self, forKey: .role)
        let rich = try? server.decodeIfPresent(JSONValue.self, forKey: .richContent)
        let decodedRich = RichContent.decode(rich ?? nil)
        if let markdown = decodedRich?.markdown {
            content = markdown
        } else {
            content = try container.decodeIfPresent(String.self, forKey: .content) ?? ""
        }
        panel = decodedRich?.panel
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
    public let epochId: String?
    /// Present when the request asks the server to compare the bound Epoch with the current snapshot.
    public let pendingChanges: Bool?

    enum CodingKeys: String, CodingKey {
        case id, messages, pendingInputRequests, latestMetrics, epochId, pendingChanges
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        messages = try container.decode([ChatMessage].self, forKey: .messages)
        pendingInputRequests = try container.decodeIfPresent([InputRequest].self, forKey: .pendingInputRequests)
        latestMetrics = try container.decodeIfPresent(ConversationMetrics.self, forKey: .latestMetrics)
        epochId = try container.decodeIfPresent(String.self, forKey: .epochId)
        pendingChanges = try container.decodeIfPresent(Bool.self, forKey: .pendingChanges)
    }
}

public struct RefreshConversationPromptResponse: Decodable, Sendable {
    public let status: String
    public let epochId: String?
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
    public let chatReady: Bool?
    public let connectionRequired: Bool?
    /// Whether shell commands run in the Seatbelt sandbox; nil from a server that does not say.
    public let shellSandbox: Bool?

    enum CodingKeys: String, CodingKey {
        case status, provider
        case chatReady = "chat_ready"
        case connectionRequired = "connection_required"
        case shellSandbox = "shell_sandbox"
    }
}

// MARK: - Structured input requests

public enum InputFieldType: String, Decodable, Sendable {
    case text, textarea, select, multiselect, boolean, number, radio, checkbox, date
}

public struct InputFieldOption: Decodable, Hashable, Sendable {
    public let label: String
    public let value: String
}

public struct InputFieldCondition: Decodable, Hashable, Sendable {
    public let field: String
    public let equals: JSONValue
}

public struct InputFormSection: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let title: String
    public let description: String?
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
    public let section: String?
    public let visibleWhen: InputFieldCondition?
    public let min: Int?
    public let max: Int?
    public let minLength: Int?
    public let maxLength: Int?
    public var id: String { name }

    enum CodingKeys: String, CodingKey {
        case name, label, description, type, required, placeholder, defaultValue, options, section, visibleWhen, min, max, minLength, maxLength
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
        section = try container.decodeIfPresent(String.self, forKey: .section)
        visibleWhen = try container.decodeIfPresent(InputFieldCondition.self, forKey: .visibleWhen)
        min = try container.decodeIfPresent(Int.self, forKey: .min)
        max = try container.decodeIfPresent(Int.self, forKey: .max)
        minLength = try container.decodeIfPresent(Int.self, forKey: .minLength)
        maxLength = try container.decodeIfPresent(Int.self, forKey: .maxLength)
    }
}

public struct InputRequestSpec: Decodable, Hashable, Sendable {
    public let kind: String
    public let version: Int
    public let columns: Int
    public let sections: [InputFormSection]
    public let title: String
    public let description: String?
    public let submitLabel: String?
    public let cancelLabel: String?
    public let fields: [InputFieldSpec]

    enum CodingKeys: String, CodingKey {
        case kind, version, columns, sections, title, description, submitLabel, cancelLabel, fields
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        kind = try container.decodeIfPresent(String.self, forKey: .kind) ?? "form"
        version = try container.decodeIfPresent(Int.self, forKey: .version) ?? 1
        columns = try container.decodeIfPresent(Int.self, forKey: .columns) ?? 1
        sections = try container.decodeIfPresent([InputFormSection].self, forKey: .sections) ?? []
        title = try container.decode(String.self, forKey: .title)
        description = try container.decodeIfPresent(String.self, forKey: .description)
        submitLabel = try container.decodeIfPresent(String.self, forKey: .submitLabel)
        cancelLabel = try container.decodeIfPresent(String.self, forKey: .cancelLabel)
        fields = try container.decode([InputFieldSpec].self, forKey: .fields)
    }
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
    case chat, search, automations, agents, skills, studios, sessions, workflows, brain, learning, experiments, machine

    /// Sections listed under the chat row, in sidebar order.
    public static let sections: [Destination] = [.workflows] + workspaceSections

    /// Sections under the sidebar's Workspace heading.
    public static let workspaceSections: [Destination] = [
        .automations, .agents, .studios, .skills, .brain, .learning, .experiments, .machine,
    ]

    public var title: String {
        switch self {
        case .chat: "Chat"
        case .search: "Search"
        case .automations: "Automations"
        case .agents: "Agents"
        case .skills: "Skills"
        case .studios: "Studios"
        case .sessions: "Agent Sessions"
        case .workflows: "Workflows"
        case .brain: "Brain"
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
        case .studios: "macwindow"
        case .sessions: "tray"
        case .workflows: "arrow.triangle.branch"
        case .brain: "brain"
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
        case .workflows: "/api/workflows"
        case .skills, .studios, .brain, .learning, .experiments, .machine: nil
        case .automations: "/api/cron"
        case .chat, .search: nil
        }
    }
}
