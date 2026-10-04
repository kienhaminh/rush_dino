import Foundation

public struct BrainMemoryFile: Decodable, Identifiable, Sendable {
    public let name: String
    public let path: String
    public let exists: Bool
    public let updatedAt: String?
    public let sizeBytes: UInt64
    public let lineCount: Int
    public let content: String

    public var id: String { path }
    public var isDaily: Bool { name.hasPrefix("memory/daily/") }
}

public struct BrainMemoryState: Decodable, Sendable {
    public let memory: BrainMemoryFile
    public let soul: BrainMemoryFile?
    public let identityFiles: [BrainMemoryFile]?
    public let dailyFiles: [BrainMemoryFile]
    public let injectedContext: [BrainInjectedContextFile]
    public let truncationWarnings: [String]
}

public struct BrainInjectedContextFile: Decodable, Sendable {
    public let label: String
    public let content: String
    public let truncated: Bool
    public let originalLen: Int
}

public struct BrainFact: Decodable, Identifiable, Sendable {
    public let id: String
    public let subject: String
    public let predicate: String
    public let object: String
    public let confidence: Double
    public let supportCount: Int
    public let lastSeenAt: String
    public let evidence: [String]

    enum CodingKeys: String, CodingKey {
        case id, subject, predicate, object, confidence, evidence
        case supportCount = "support_count"
        case lastSeenAt = "last_seen_at"
    }
}

public struct BrainFactsResponse: Decodable, Sendable {
    public let items: [BrainFact]
}

struct BrainFileRequest: Encodable {
    let filename: String?
    let content: String
}
