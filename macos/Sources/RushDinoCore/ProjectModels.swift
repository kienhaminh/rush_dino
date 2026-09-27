import Foundation

public struct ProjectListResponse: Decodable, Sendable {
    public let items: [ProjectSummary]

    public init(items: [ProjectSummary]) {
        self.items = items
    }
}

public struct ProjectFolder: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let projectId: String
    public let path: String
    public let name: String
    public let createdAt: String

    public init(id: String, projectId: String, path: String, name: String, createdAt: String) {
        self.id = id
        self.projectId = projectId
        self.path = path
        self.name = name
        self.createdAt = createdAt
    }

    enum CodingKeys: String, CodingKey {
        case id, projectId, path, name, createdAt
    }
}

public struct ProjectFolderListResponse: Decodable, Sendable {
    public let items: [ProjectFolder]

    public init(items: [ProjectFolder]) {
        self.items = items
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
    public let planCount: Int
    public let folders: [ProjectFolder]?
    public let createdAt: String
    public let updatedAt: String
    /// Per-Project overrides; nil falls back to the `[limits]` default.
    public let dailyUsdCap: Double?
    public let dailyTokensCap: Int?

    public init(
        id: String,
        name: String,
        description: String,
        path: String,
        planCount: Int,
        folders: [ProjectFolder]? = nil,
        createdAt: String,
        updatedAt: String,
        dailyUsdCap: Double? = nil,
        dailyTokensCap: Int? = nil
    ) {
        self.id = id
        self.name = name
        self.description = description
        self.path = path
        self.planCount = planCount
        self.folders = folders
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.dailyUsdCap = dailyUsdCap
        self.dailyTokensCap = dailyTokensCap
    }

    enum CodingKeys: String, CodingKey {
        case id, name, description, path, planCount, folders, createdAt, updatedAt, dailyUsdCap, dailyTokensCap
    }
}

public struct ProjectDetail: Decodable, Identifiable, Sendable {
    public let project: ProjectSummary
    public let plans: [PlanSummary]
    /// Conversations bound to this project, newest first.
    public let conversations: [ConversationSummary]
    /// Recent runs in those conversations, whether or not a Plan exists.
    public let activity: [ProjectActivity]

    public var id: String { project.id }
    public var folders: [ProjectFolder] { project.folders ?? [] }

    public init(
        project: ProjectSummary,
        plans: [PlanSummary],
        conversations: [ConversationSummary] = [],
        activity: [ProjectActivity] = []
    ) {
        self.project = project
        self.plans = plans
        self.conversations = conversations
        self.activity = activity
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        project = try container.decode(ProjectSummary.self, forKey: .project)
        plans = try container.decode([PlanSummary].self, forKey: .plans)
        conversations = try container.decodeIfPresent([ConversationSummary].self, forKey: .conversations) ?? []
        activity = try container.decodeIfPresent([ProjectActivity].self, forKey: .activity) ?? []
    }

    enum CodingKeys: String, CodingKey {
        case project, plans, conversations, activity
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

public enum ProjectConversationPicker {
    /// The project's most recently updated bound conversation.
    public static func pick(projectID: String, from conversations: [ConversationSummary]) -> String? {
        conversations
            .filter { $0.projectID == projectID }
            .max { ($0.updatedAt ?? "") < ($1.updatedAt ?? "") }?
            .id
    }
}

public struct CreateProjectConversationRequest: Encodable, Sendable {
    public let title: String?

    public init(title: String? = nil) {
        self.title = title
    }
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

public struct LinkPlanRequest: Encodable, Sendable {
    public let planId: String

    public init(planId: String) {
        self.planId = planId
    }

    enum CodingKeys: String, CodingKey {
        case planId
    }
}
