import Foundation

/// A teammate that has the skill on its list.
public struct SkillUser: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String

    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

/// One skill of `GET /api/skills`: a bundled one, or one the operator wrote.
public struct SkillRecord: Decodable, Identifiable, Hashable, Sendable {
    public let name: String
    public let description: String
    public let instructions: String
    public let path: String
    public let tools: [String]
    public let isBuiltIn: Bool
    public let usedBy: [SkillUser]
    public var id: String { name }

    public init(
        name: String, description: String, instructions: String, path: String, tools: [String] = [],
        isBuiltIn: Bool = false, usedBy: [SkillUser] = []
    ) {
        self.name = name
        self.description = description
        self.instructions = instructions
        self.path = path
        self.tools = tools
        self.isBuiltIn = isBuiltIn
        self.usedBy = usedBy
    }

    enum CodingKeys: String, CodingKey {
        case name, description, instructions, path, tools, isBuiltIn, usedBy
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decode(String.self, forKey: .name)
        description = try container.decode(String.self, forKey: .description)
        instructions = try container.decode(String.self, forKey: .instructions)
        path = try container.decode(String.self, forKey: .path)
        tools = try container.decodeIfPresent([String].self, forKey: .tools) ?? []
        isBuiltIn = try container.decodeIfPresent(Bool.self, forKey: .isBuiltIn) ?? false
        usedBy = try container.decodeIfPresent([SkillUser].self, forKey: .usedBy) ?? []
    }
}

public struct SkillListResponse: Decodable, Sendable {
    public let items: [SkillRecord]
}

extension APIClient {
    public func getSkillRecords() async throws -> [SkillRecord] {
        try await get("/api/skills", as: SkillListResponse.self).items
    }

    public func saveSkill(name: String, description: String, instructions: String, tools: [String]) async throws {
        try await send("POST", "/api/skills", body: .object([
            "name": .string(name),
            "description": .string(description),
            "instructions": .string(instructions),
            "tools": .array(tools.map(JSONValue.string)),
        ]))
    }

    public func deleteSkill(name: String) async throws {
        try await send("DELETE", "/api/skills/\(Self.pathSegment(name))")
    }
}
