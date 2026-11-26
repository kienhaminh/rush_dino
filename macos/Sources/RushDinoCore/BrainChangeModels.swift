import Foundation

/// One entry of Brain's changelog: what a bot added, edited, retired or deleted.
public struct BrainChange: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let at: String
    /// `dreamer`, or `main` for a pin Main created from the user's words.
    public let actor: String
    /// `memory`, `guidance` or `pin`.
    public let kind: String
    /// `added`, `edited`, `retired` or `deleted`.
    public let action: String
    /// The text after the change; for a retire or delete, the text it took away.
    public let text: String?
    public let previousText: String?
    /// Whether the operator can undo it now.
    public let undoable: Bool
    public let undoneAt: String?

    public init(
        id: String, at: String, actor: String, kind: String, action: String,
        text: String?, previousText: String? = nil, undoable: Bool = false, undoneAt: String? = nil
    ) {
        self.id = id
        self.at = at
        self.actor = actor
        self.kind = kind
        self.action = action
        self.text = text
        self.previousText = previousText
        self.undoable = undoable
        self.undoneAt = undoneAt
    }

    /// Whether the change took the text away.
    public var removes: Bool { action == "retired" || action == "deleted" }
}

/// Why the operator undoes a change; the Dreamer learns from it.
public enum UndoReason: String, CaseIterable, Sendable {
    case wrong, unclear, notNow = "not_now"

    public var title: String {
        switch self {
        case .wrong: "It's wrong"
        case .unclear: "It's unclear"
        case .notNow: "Not now"
        }
    }
}

struct BrainChangesResponse: Decodable {
    let changes: [BrainChange]
}

extension APIClient {
    /// Brain's changelog, newest first.
    public func brainChanges(limit: Int = 20) async throws -> [BrainChange] {
        let response: BrainChangesResponse = try await get("/api/brain/changes?limit=\(limit)")
        return response.changes
    }

    /// Undoes a change the Dreamer applied; a second undo of the same change is refused (409).
    public func undoBrainChange(id: String, reason: UndoReason) async throws {
        try await send(
            "POST", "/api/dreams/journal/\(Self.pathSegment(id))/undo",
            body: .object(["reason": .string(reason.rawValue)])
        )
    }
}
