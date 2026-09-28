import Foundation

extension APIClient {
    public func channelMetrics(
        range: MetricsRange,
        tzOffsetMinutes: Int = 0,
        conversationID: String? = nil
    ) async throws -> ChannelMetricsResponse {
        var queryItems = [
            URLQueryItem(name: "range", value: range.rawValue),
            URLQueryItem(name: "tzOffsetMinutes", value: String(tzOffsetMinutes)),
        ]
        if let conversationID {
            queryItems.append(URLQueryItem(name: "conversationId", value: conversationID))
        }
        var components = URLComponents()
        components.queryItems = queryItems
        let query = components.percentEncodedQuery ?? ""
        return try await get("/api/channels/telegram/metrics?\(query)")
    }
}
