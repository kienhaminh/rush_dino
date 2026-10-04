import Foundation

/// How freely an agent acts: L0 asks before every call, L1 asks about what it has not been
/// allowed, L2 never asks.
public enum TrustLevel: Int, CaseIterable, Identifiable, Sendable {
    case l0, l1, l2

    public var id: Int { rawValue }
    public var title: String { "L\(rawValue)" }
}

public enum TrustCategory: String, CaseIterable, Identifiable, Sendable {
    case shell, files

    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .shell: "Shell"
        case .files: "Files"
        }
    }
}

/// An agent's trust per category from `GET /api/agents/trust`.
public struct AgentTrust: Decodable, Identifiable, Hashable, Sendable {
    public let agentId: String
    public let name: String
    public let emoji: String?
    public let shell: Int
    public let files: Int

    public var id: String { agentId }

    public init(agentId: String, name: String, emoji: String? = nil, shell: Int, files: Int) {
        self.agentId = agentId
        self.name = name
        self.emoji = emoji
        self.shell = shell
        self.files = files
    }

    public func level(_ category: TrustCategory) -> TrustLevel {
        TrustLevel(rawValue: category == .shell ? shell : files) ?? .l2
    }
}

extension APIClient {
    public func agentTrust() async throws -> [AgentTrust] {
        struct Response: Decodable { let items: [AgentTrust] }
        return try await get("/api/agents/trust", as: Response.self).items
    }

    public func setAgentTrust(agent: String, category: TrustCategory, level: TrustLevel) async throws {
        try await send("PATCH", "/api/agents/\(Self.pathSegment(agent))/trust", body: .object([
            "category": .string(category.rawValue), "level": .number(Double(level.rawValue)),
        ]))
    }
}
