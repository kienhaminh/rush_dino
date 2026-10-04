import Foundation

/// One skill of `GET /api/skills`: a bundled one, or one the operator wrote.
public struct SkillRecord: Decodable, Identifiable, Hashable, Sendable {
    public let name: String
    public let description: String
    public let instructions: String
    public let path: String
    public let tools: [String]
    public let isBuiltIn: Bool
    public var id: String { name }

    public init(
        name: String, description: String, instructions: String, path: String, tools: [String] = [],
        isBuiltIn: Bool = false
    ) {
        self.name = name
        self.description = description
        self.instructions = instructions
        self.path = path
        self.tools = tools
        self.isBuiltIn = isBuiltIn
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
