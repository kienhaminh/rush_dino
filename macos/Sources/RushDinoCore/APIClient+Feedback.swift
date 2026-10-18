import Foundation

extension APIClient {
    private func responsePath(conversationID: String, messageID: String) -> String {
        "/api/conversations/\(Self.pathSegment(conversationID))/messages/\(Self.pathSegment(messageID))"
    }

    /// Reports that the app displayed this reply, so continuing without correcting it counts as
    /// acceptance. Repeated reports keep the first.
    public func markResponseSeen(conversationID: String, messageID: String) async throws {
        try await postJSON(responsePath(conversationID: conversationID, messageID: messageID) + "/seen", body: nil)
    }

    /// Rates one reply or corrects it; both are the user's feedback.
    public func sendResponseFeedback(
        conversationID: String, messageID: String, feedback: ResponseFeedback
    ) async throws {
        let body = try JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(feedback))
        try await postJSON(responsePath(conversationID: conversationID, messageID: messageID) + "/feedback", body: body)
    }
}
