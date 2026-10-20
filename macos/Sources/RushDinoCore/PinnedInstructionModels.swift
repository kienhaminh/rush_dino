import Foundation

/// An explicit user instruction, quoted verbatim, that reaches Main and briefs in its scope.
public struct PinnedInstruction: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    /// The Project it holds in; `nil` holds everywhere.
    public let projectId: String?
    public let text: String
    public let subject: String
    /// What the instruction sets, e.g. "response language"; a newer pin on it replaces this one.
    public let attribute: String
    public let conversationId: String?
    public let sourceMessageId: String?
    public let createdAt: String
    public let updatedAt: String
    /// Whether it fits the delivery budget of its own scope: Main's for a global pin, its
    /// Project's for a Project pin.
    public let delivered: Bool
    /// For a global pin, the ids of the Projects whose own pins leave it out of their briefs.
    public let crowdedOutIn: [String]
}

/// Pins of one scope, as the Learning page lists them.
public struct PinnedInstructionGroup: Identifiable, Hashable, Sendable {
    /// The Project's id, or "global".
    public let id: String
    public let title: String
    public let pins: [PinnedInstruction]
}

public struct PinnedInstructionList: Decodable, Sendable {
    public let pins: [PinnedInstruction]
    /// Characters of pins delivered per scope.
    public let budgetChars: Int

    public init(pins: [PinnedInstruction], budgetChars: Int) {
        self.pins = pins
        self.budgetChars = budgetChars
    }

    /// Global pins first, then each Project's, Projects ordered by name.
    public func groups(projectNames: [String: String]) -> [PinnedInstructionGroup] {
        let global = pins.filter { $0.projectId == nil }
        let projects = Dictionary(grouping: pins.filter { $0.projectId != nil }) { $0.projectId ?? "" }
            .map { id, pins in
                PinnedInstructionGroup(id: id, title: projectNames[id] ?? "Unknown Project", pins: pins)
            }
            .sorted { ($0.title.localizedLowercase, $0.id) < ($1.title.localizedLowercase, $1.id) }
        let everywhere = global.isEmpty
            ? [] : [PinnedInstructionGroup(id: "global", title: "Everywhere", pins: global)]
        return everywhere + projects
    }
}
