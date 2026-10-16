import Foundation

public struct AgentListResponse: Decodable, Sendable {
    public let items: [AgentSummary]
}

public struct AgentProjectAssignment: Decodable, Hashable, Sendable {
    public let projectID: String
    public let projectName: String
    public let role: String
    public let managerAgentID: String?
    public let sessionID: String

    enum CodingKeys: String, CodingKey {
        case projectID = "projectId", projectName, role
        case managerAgentID = "managerAgentId", sessionID = "sessionId"
    }
}

public struct AgentSummary: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let emoji: String
    public let workspace: String
    public let description: String
    public let tools: String?
    public let inboxEnabled: Bool
    public let dataCapable: Bool
    public let claimTags: String?
    public let projectID: String?
    public let projectName: String?
    public let teamRole: String?
    public let managerAgentID: String?
    public let projectAssignments: [AgentProjectAssignment]
    public let health: ItemHealth

    /// Projects where this shared agent definition has a project-scoped session.
    public var projectAssignmentSummary: String? {
        guard !projectAssignments.isEmpty else { return nil }
        let count = projectAssignments.count
        let label = count == 1 ? "Project" : "Projects"
        let names = projectAssignments.map(\.projectName).filter { !$0.isEmpty }
        let suffix = names.isEmpty ? "" : " · \(names.joined(separator: ", "))"
        return "Assigned to \(count) \(label)\(suffix)"
    }

    enum CodingKeys: String, CodingKey {
        case id, name, emoji, workspace, description, tools, inboxEnabled, dataCapable, claimTags
        case projectID = "projectId", projectName, teamRole, managerAgentID = "managerAgentId", projectAssignments
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        name = try container.decode(String.self, forKey: .name)
        emoji = try container.decode(String.self, forKey: .emoji)
        workspace = try container.decode(String.self, forKey: .workspace)
        description = try container.decode(String.self, forKey: .description)
        tools = try container.decodeIfPresent(String.self, forKey: .tools)
        inboxEnabled = try container.decode(Bool.self, forKey: .inboxEnabled)
        dataCapable = try container.decode(Bool.self, forKey: .dataCapable)
        claimTags = try container.decodeIfPresent(String.self, forKey: .claimTags)
        projectID = try container.decodeIfPresent(String.self, forKey: .projectID)
        projectName = try container.decodeIfPresent(String.self, forKey: .projectName)
        teamRole = try container.decodeIfPresent(String.self, forKey: .teamRole)
        managerAgentID = try container.decodeIfPresent(String.self, forKey: .managerAgentID)
        projectAssignments = try container.decodeIfPresent([AgentProjectAssignment].self, forKey: .projectAssignments) ?? []
        health = try ItemHealth(from: decoder)
    }
}

public struct AgentFile: Decodable, Hashable, Sendable {
    public let name: String
    public let path: String
    public let size: String
    public let updatedAt: String
    public let missing: Bool
    public let content: String
}

public struct AgentTool: Decodable, Hashable, Sendable {
    public let id: String
    public let label: String
    public let description: String
    public let enabled: Bool
    public let source: String
}

public struct AgentToolSection: Decodable, Hashable, Sendable {
    public let id: String
    public let label: String
    public let tools: [AgentTool]
}

public struct AgentSkill: Decodable, Hashable, Sendable {
    public let name: String
    public let description: String
    public let group: String
    public let source: String
    public let enabled: Bool
}

public struct AgentRuntime: Decodable, Sendable {
    public let files: [AgentFile]
    public let toolsProfile: String
    public let toolSections: [AgentToolSection]
    public let skills: [AgentSkill]
}

public struct PersistAgentRequest: Encodable, Sendable {
    public let name: String
    public let description: String
    public let systemPrompt: String
    public let icon: String?
    public let tools: String?
    public let skills: String?
    public let inboxEnabled: Bool?
    public let dataCapable: Bool
    public let claimTags: String?
    public let create: Bool

    public init(
        name: String,
        description: String,
        systemPrompt: String = "",
        icon: String? = nil,
        tools: String? = nil,
        skills: String? = nil,
        inboxEnabled: Bool? = nil,
        dataCapable: Bool = false,
        claimTags: String? = nil,
        create: Bool = false
    ) {
        self.name = name
        self.description = description
        self.systemPrompt = systemPrompt
        self.icon = icon
        self.tools = tools
        self.skills = skills
        self.inboxEnabled = inboxEnabled
        self.dataCapable = dataCapable
        self.claimTags = claimTags
        self.create = create
    }
}

public struct RegisteredToolItem: Decodable, Hashable, Identifiable, Sendable {
    public var id: String { name }
    public let name: String
    public let description: String

    public init(name: String, description: String = "") {
        self.name = name
        self.description = description
    }

    public static let fallbackTools: [RegisteredToolItem] = [
        RegisteredToolItem(name: "read", description: "Read files from workspace"),
        RegisteredToolItem(name: "write", description: "Create or overwrite files"),
        RegisteredToolItem(name: "edit", description: "Edit existing files"),
        RegisteredToolItem(name: "bash", description: "Execute shell commands"),
        RegisteredToolItem(name: "glob", description: "Find files by pattern matching"),
        RegisteredToolItem(name: "grep", description: "Search file contents by regex"),
        RegisteredToolItem(name: "web_search", description: "Search the web"),
        RegisteredToolItem(name: "web_fetch", description: "Fetch web content"),
        RegisteredToolItem(name: "agent_inbox", description: "Receive messages from other agents"),
        RegisteredToolItem(name: "image", description: "Generate or inspect images"),
        RegisteredToolItem(name: "workflow", description: "Create or inspect background workflows"),
        RegisteredToolItem(name: "spawn_agent", description: "Spawn a sub-agent to perform tasks"),
        RegisteredToolItem(name: "delegate", description: "Delegate tasks to another agent"),
        RegisteredToolItem(name: "memory_search", description: "Search agent memories"),
        RegisteredToolItem(name: "memory_write", description: "Save notes to memory"),
    ]
}

/// An installed skill that can be attached to an agent.
public struct AvailableSkill: Decodable, Hashable, Identifiable, Sendable {
    public var id: String { name }
    public let name: String
    public let description: String

    public init(name: String, description: String = "") {
        self.name = name
        self.description = description
    }
}

public struct AvailableSkillsResponse: Decodable, Sendable {
    public let items: [AvailableSkill]
}

public struct RegisteredToolsResponse: Decodable, Sendable {
    public let tools: [RegisteredToolItem]
}
