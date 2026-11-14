import Foundation

/// The kind of a general UI action; the server fixes the tools of its session by it.
public enum BackgroundRunKind: String, Encodable, Sendable {
    case machineReview = "machine_review"
    case diskReview = "disk_review"
}

public struct BackgroundRunRequest: Encodable, Sendable {
    public let message: String
    public let title: String?
    public let kind: BackgroundRunKind?

    public init(message: String, title: String? = nil, kind: BackgroundRunKind? = nil) {
        self.message = message
        self.title = title
        self.kind = kind
    }
}

public struct BackgroundRunListResponse: Decodable, Sendable {
    public let items: [BackgroundRun]
}

public struct BackgroundRun: Decodable, Identifiable, Hashable, Sendable {
    public let id: String
    public let kind: String
    public let sessionId: String?
    public let conversationId: String?
    public let state: String
    public let title: String
    public let inputText: String?
    public let outputText: String?
    public let error: String?
    public let traceId: String?
    public let source: String?
    public let createdAt: String
    public let updatedAt: String
    public let parentSessionId: String?
    public let parentRunId: String?
    public let parentTitle: String?

}

extension BackgroundRun {
    public var sourceConversationID: String? {
        sessionId ?? conversationId
    }

    public var isActive: Bool {
        ["queued", "running", "awaiting_input", "awaiting_approval", "blocked", "initializing"].contains(state.lowercased())
    }
}
