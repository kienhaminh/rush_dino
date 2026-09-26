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
    public let workflowCount: Int
    public let folders: [ProjectFolder]?
    public let createdAt: String
    public let updatedAt: String

    public init(
        id: String,
        name: String,
        description: String,
        path: String,
        workflowCount: Int,
        folders: [ProjectFolder]? = nil,
        createdAt: String,
        updatedAt: String
    ) {
        self.id = id
        self.name = name
        self.description = description
        self.path = path
        self.workflowCount = workflowCount
        self.folders = folders
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }

    enum CodingKeys: String, CodingKey {
        case id, name, description, path, workflowCount, folders, createdAt, updatedAt
    }
}

public struct ProjectDetail: Decodable, Identifiable, Sendable {
    public let project: ProjectSummary
    public let workflows: [WorkflowSummary]

    public var id: String { project.id }
    public var folders: [ProjectFolder] { project.folders ?? [] }

    public init(project: ProjectSummary, workflows: [WorkflowSummary]) {
        self.project = project
        self.workflows = workflows
    }

    enum CodingKeys: String, CodingKey {
        case project, workflows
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

public struct LinkWorkflowRequest: Encodable, Sendable {
    public let workId: String

    public init(workId: String) {
        self.workId = workId
    }

    enum CodingKeys: String, CodingKey {
        case workId
    }
}
