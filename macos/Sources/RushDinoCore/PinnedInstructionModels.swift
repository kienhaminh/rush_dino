import Foundation

/// An explicit user instruction, quoted verbatim, that reaches Main and its briefs.
public struct PinnedInstruction: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let text: String
    public let subject: String
    /// What the instruction sets, e.g. "response language"; a newer pin on it replaces this one.
    public let attribute: String
    public let conversationId: String?
    public let sourceMessageId: String?
    public let createdAt: String
    public let updatedAt: String
    /// Whether it fits Main's delivery budget.
    public let delivered: Bool
}

public struct PinnedInstructionList: Decodable, Sendable {
    public let pins: [PinnedInstruction]
    /// Characters of pins delivered.
    public let budgetChars: Int
}
