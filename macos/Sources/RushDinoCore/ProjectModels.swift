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

    public var id: String { project.id }
    public var folders: [ProjectFolder] { project.folders ?? [] }

    public init(project: ProjectSummary, plans: [PlanSummary]) {
        self.project = project
        self.plans = plans
    }

    enum CodingKeys: String, CodingKey {
        case project, plans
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
