import Foundation
import RushDinoCore

/// Seen reports and 👍/👎 on Main's replies (ADR 0035).
extension AppStore {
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
