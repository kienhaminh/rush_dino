import Foundation

public struct ConversationSummary: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let title: String
}

public enum ChatRole: String, Codable, Sendable {
    case system, user, assistant, tool
}

public struct ChatMessage: Codable, Identifiable, Hashable, Sendable {
    public var id: String
    public var role: ChatRole
    public var content: String
    public var createdAt: String?

    public init(role: ChatRole, content: String, id: String = UUID().uuidString, createdAt: String? = nil) {
        self.id = id
        self.role = role
        self.content = content
        self.createdAt = createdAt
    }

    enum CodingKeys: String, CodingKey {
        case id, role, content
        case createdAt = "created_at"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        // Server-loaded messages may arrive without ids; views key off them.
        let id = try container.decodeIfPresent(String.self, forKey: .id) ?? ""
        self.id = id.isEmpty ? UUID().uuidString : id
        role = try container.decode(ChatRole.self, forKey: .role)
        content = try container.decodeIfPresent(String.self, forKey: .content) ?? ""
        createdAt = try container.decodeIfPresent(String.self, forKey: .createdAt)
    }
}

public struct ConversationDetail: Decodable, Sendable {
    public let id: String
    public let messages: [ChatMessage]
}

public struct ListResponse<T: Decodable & Sendable>: Decodable, Sendable {
    public let items: [T]
}

public struct HealthResponse: Decodable, Sendable {
    public let status: String
    public let provider: String?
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

    enum CodingKeys: String, CodingKey {
        case requestId = "request_id"
        case conversationId = "conversation_id"
        case payload
    }

    struct Payload: Decodable { let spec: InputRequestSpec }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        requestId = try container.decode(String.self, forKey: .requestId)
        conversationId = try container.decodeIfPresent(String.self, forKey: .conversationId)
        spec = try container.decode(Payload.self, forKey: .payload).spec
    }
}

// MARK: - Navigation

/// Sidebar navigation destinations (workspace sections).
public enum Destination: String, CaseIterable, Hashable, Sendable {
    case chat, search, automations, kanban, agents, sessions, workflows, knowledgeGraph, approvals, logs

    public static let quick: [Destination] = [.search, .automations, .kanban]
    public static let workspace: [Destination] = [
        .agents, .sessions, .workflows, .knowledgeGraph, .approvals, .logs,
    ]

    public var title: String {
        switch self {
        case .chat: "New chat"
        case .search: "Search"
        case .automations: "Automations"
        case .kanban: "Kanban"
        case .agents: "Agents"
        case .sessions: "Sessions"
        case .workflows: "Workflows"
        case .knowledgeGraph: "Knowledge Graph"
        case .approvals: "Approvals"
        case .logs: "Logs"
        }
    }

    /// SF Symbol shown in the sidebar.
    public var symbol: String {
        switch self {
        case .chat: "square.and.pencil"
        case .search: "magnifyingglass"
        case .automations: "calendar.badge.clock"
        case .kanban: "rectangle.split.3x1"
        case .agents: "person.2"
        case .sessions: "tray"
        case .workflows: "arrow.triangle.branch"
        case .knowledgeGraph: "point.3.connected.trianglepath.dotted"
        case .approvals: "checkmark.shield"
        case .logs: "terminal"
        }
    }

    /// REST path used to load the section's resource list, if any.
    public var apiPath: String? {
        switch self {
        case .agents: "/api/agents"
        case .sessions: "/api/sessions"
        case .workflows: "/api/workflows"
        case .knowledgeGraph: "/api/graph/facts"
        case .approvals: "/api/approvals"
        case .logs: "/api/logs?limit=200"
        case .automations: "/api/cron"
        case .kanban: "/api/kanban/board"
        case .chat, .search: nil
        }
    }
}
