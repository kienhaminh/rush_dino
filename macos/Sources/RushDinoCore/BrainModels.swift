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

struct BrainFileRequest: Encodable {
    let filename: String?
    let content: String
}
