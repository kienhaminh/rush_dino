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

/// The eval suite of a skill and how its last run ended.
public struct SkillEvals: Decodable, Hashable, Sendable {
    public let suiteId: String
    public let inputs: Int
    public let lastRun: SkillEvalRun?

    public init(suiteId: String, inputs: Int, lastRun: SkillEvalRun?) {
        self.suiteId = suiteId
        self.inputs = inputs
        self.lastRun = lastRun
    }
}

public struct SkillEvalRun: Decodable, Hashable, Sendable {
    public let runId: String
    public let experimentId: String
    /// `passed`, `failed` or `running`.
    public let status: String
    public let at: String

    public init(runId: String, experimentId: String, status: String, at: String) {
        self.runId = runId
        self.experimentId = experimentId
        self.status = status
        self.at = at
    }

    public var date: Date? {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return fractional.date(from: at) ?? ISO8601DateFormatter().date(from: at)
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
    public let evals: SkillEvals?
    public var id: String { name }

    public init(
        name: String, description: String, instructions: String, path: String, tools: [String] = [],
        isBuiltIn: Bool = false, usedBy: [SkillUser] = [], evals: SkillEvals? = nil
    ) {
        self.name = name
        self.description = description
        self.instructions = instructions
        self.path = path
        self.tools = tools
        self.isBuiltIn = isBuiltIn
        self.usedBy = usedBy
        self.evals = evals
    }

    enum CodingKeys: String, CodingKey {
        case name, description, instructions, path, tools, isBuiltIn, usedBy, evals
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
        evals = try container.decodeIfPresent(SkillEvals.self, forKey: .evals)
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
