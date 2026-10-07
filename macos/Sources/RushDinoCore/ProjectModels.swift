import Foundation

public struct ProjectListResponse: Decodable, Sendable {
    public let items: [ProjectSummary]
}

public struct ProjectFolder: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let projectId: String
    public let path: String
    public let name: String
    public let createdAt: String

    enum CodingKeys: String, CodingKey {
        case id, projectId, path, name, createdAt
    }
}

public struct AddProjectFolderRequest: Encodable, Sendable {
    public let path: String
    public let name: String?

    public init(path: String, name: String? = nil) {
        self.path = path
        self.name = name
    }

    enum CodingKeys: String, CodingKey {
        case path, name
    }
}

public struct ProjectSummary: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let description: String
    public let path: String
    public let workflowCount: Int
    public let folders: [ProjectFolder]?
    public let createdAt: String
    public let updatedAt: String
    /// Per-Project overrides; nil falls back to the `[limits]` default.
    public let dailyUsdCap: Double?
    public let pmAgentId: String?
    /// Project-owned runtime session for the globally shared PM agent.
    public let pmSessionId: String?
    public let pmState: String?

    enum CodingKeys: String, CodingKey {
        case id, name, description, path, workflowCount, folders, createdAt, updatedAt
        case dailyUsdCap, pmAgentId, pmSessionId, pmState
    }
}

public struct ProjectPMStatus: Decodable, Sendable {
    public let agentId: String?
    public let state: String
    public let error: String?
}

public struct ProjectDetail: Decodable, Identifiable, Sendable {
    public let project: ProjectSummary
    public let workflows: [WorkflowSummary]
    /// Historical conversations associated with this project, newest first.
    public let conversations: [ConversationSummary]
    /// Recent runs in those conversations, whether or not a Workflow exists.
    public let activity: [ProjectActivity]

    public var id: String { project.id }
    public var folders: [ProjectFolder] { project.folders ?? [] }

    public init(
        project: ProjectSummary,
        workflows: [WorkflowSummary],
        conversations: [ConversationSummary] = [],
        activity: [ProjectActivity] = []
    ) {
        self.project = project
        self.workflows = workflows
        self.conversations = conversations
        self.activity = activity
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        project = try container.decode(ProjectSummary.self, forKey: .project)
        workflows = try container.decode([WorkflowSummary].self, forKey: .workflows)
        conversations = try container.decodeIfPresent([ConversationSummary].self, forKey: .conversations) ?? []
        activity = try container.decodeIfPresent([ProjectActivity].self, forKey: .activity) ?? []
    }

    enum CodingKeys: String, CodingKey {
        case project, workflows, conversations, activity
    }
}

public struct ProjectActivity: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let conversationId: String
    public let kind: String
    public let state: String
    public let title: String
    public let createdAt: String
    public let completedAt: String?
    public let taskId: String?
    public let traceId: String?
    public let executions: ProjectActivityExecutions?
}

public struct ProjectActivityExecutions: Decodable, Hashable, Sendable {
    public let total: Int
    public let running: Int
    public let failed: Int
    public let unknown: Int
    public let cleanupUnconfirmed: Int
}

public struct CreateProjectRequest: Encodable, Sendable {
    public let name: String
    public let description: String?
    public let path: String?

    public init(name: String, description: String? = nil, path: String? = nil) {
        self.name = name
        self.description = description
        self.path = path
    }

    enum CodingKeys: String, CodingKey {
        case name, description, path
    }
}

public struct UpdateProjectRequest: Encodable, Sendable {
    public let name: String?
    public let description: String?
    public let path: String?

    public init(name: String? = nil, description: String? = nil, path: String? = nil) {
        self.name = name
        self.description = description
        self.path = path
    }

    enum CodingKeys: String, CodingKey {
        case name, description, path
    }
}

public struct LinkWorkflowRequest: Encodable, Sendable {
    public let workflowId: String

    public init(workflowId: String) {
        self.workflowId = workflowId
    }

    enum CodingKeys: String, CodingKey {
        case workflowId
    }
}

extension ProjectActivity {
    public var isActive: Bool {
        completedAt == nil && [
            "queued", "running", "awaiting_input", "awaiting_approval", "blocked", "initializing"
        ].contains(state.lowercased())
    }

    public var isGeneratingSpecs: Bool {
        guard isActive else { return false }
        return title.localizedCaseInsensitiveContains("Generate") && title.localizedCaseInsensitiveContains("Spec")
    }
}
