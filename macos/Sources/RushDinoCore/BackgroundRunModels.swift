import Foundation

public struct BackgroundRunRequest: Encodable, Sendable {
    public let message: String
    public let title: String?
    public let projectId: String?

    public init(message: String, title: String? = nil, projectId: String? = nil) {
        self.message = message
        self.title = title
        self.projectId = projectId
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
}
