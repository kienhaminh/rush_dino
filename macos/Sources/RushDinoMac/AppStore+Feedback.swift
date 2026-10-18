import Foundation
import RushDinoCore

/// Seen reports and 👍/👎 on replies (ADR 0035).
extension AppStore {
    /// A finished reply can be reported seen and rated; one still streaming cannot.
    func replyFeedback(conversationID: String, turn: AgentTurn) -> ReplyFeedback? {
        guard let messageID = turn.replyMessageID,
              streamingMessageId.map(turn.messageIDs.contains) != true
        else { return nil }
        return ReplyFeedback(
            messageID: messageID,
            rating: responseFeedback.ratings[messageID],
            seen: { [weak self] in self?.reportResponseSeen(conversationID: conversationID, messageID: messageID) },
            rate: { [weak self] rating, correction in
                self?.rateResponse(
                    conversationID: conversationID, messageID: messageID, rating: rating, correction: correction
                )
            }
        )
    }

    /// Reports a displayed reply once per launch; the server keeps the first report.
    func reportResponseSeen(conversationID: String, messageID: String) {
        guard let api else { return }
        Task {
            await responseFeedback.reportSeen(messageID) {
                try await api.markResponseSeen(conversationID: conversationID, messageID: messageID)
            }
        }
    }

    func rateResponse(conversationID: String, messageID: String, rating: ResponseRating, correction: String?) {
        guard let api, let feedback = ResponseFeedback(rating: rating, correction: correction) else { return }
        Task {
            do {
                try await responseFeedback.rate(messageID, rating) {
                    try await api.sendResponseFeedback(
                        conversationID: conversationID, messageID: messageID, feedback: feedback
                    )
                }
            } catch {
                self.error = "Feedback was not saved: \(error.localizedDescription)"
            }
        }
    }
}
