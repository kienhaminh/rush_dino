import Foundation

public struct PromptCacheReport: Decodable, Sendable {
    public let range: String
    public let since: String
    public let conversations: [PromptCacheConversation]
    public let selectedConversationId: String?
    public let points: [PromptCachePoint]
    public let summary: PromptCacheSummary
    public let truncated: Bool
}

public struct PromptCacheConversation: Decodable, Sendable, Identifiable {
    public let id: String
    public let title: String
    public let calls: Int
}

public struct PromptCachePoint: Decodable, Sendable, Identifiable {
    public let id: String
    public let callIndex: Int
    public let createdAt: String
    public let provider: String
    public let model: String
    public let promptTokens: Int
    public let cacheReadTokens: Int?
    public let uncachedTokens: Int?
}

public struct PromptCacheSummary: Decodable, Sendable {
    public let calls: Int
    public let reportedCalls: Int
    public let promptTokens: Int
    public let reportedPromptTokens: Int
    public let cacheReadTokens: Int
    public let hitRate: Double?
}

extension APIClient {
    public func getPromptCacheMetrics(
        range: MetricsRange, tzOffsetMinutes: Int, conversationID: String? = nil
    ) async throws -> PromptCacheReport {
        var components = URLComponents()
        components.path = "/api/metrics/prompt-cache"
        components.queryItems = [
            URLQueryItem(name: "range", value: range.rawValue),
            URLQueryItem(name: "tzOffsetMinutes", value: String(tzOffsetMinutes)),
        ]
        if let conversationID {
            components.queryItems?.append(URLQueryItem(name: "conversationId", value: conversationID))
        }
        components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        guard let path = components.string else { throw APIError(message: "Invalid metrics request") }
        return try await get(path)
    }
}
