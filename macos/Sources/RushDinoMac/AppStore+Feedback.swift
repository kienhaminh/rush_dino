import Foundation
import RushDinoCore

/// Seen reports and 👍/👎 on Main's replies (ADR 0035).
extension AppStore {
    /// Reports a displayed reply once per launch; the server keeps the first report.
    func reportResponseSeen(conversationID: String, messageID: String) {
        guard let api, reportedSeenMessageIDs.insert(messageID).inserted else { return }
        Task {
            do {
                try await api.markResponseSeen(conversationID: conversationID, messageID: messageID)
            } catch {
                reportedSeenMessageIDs.remove(messageID)
            }
        }
    }

    func rateResponse(conversationID: String, messageID: String, rating: ResponseRating, correction: String?) {
        guard let api, let feedback = ResponseFeedback(rating: rating, correction: correction) else { return }
        let previous = responseRatings[messageID]
        responseRatings[messageID] = rating
        Task {
            do {
                try await api.sendResponseFeedback(
                    conversationID: conversationID, messageID: messageID, feedback: feedback
                )
            } catch {
                responseRatings[messageID] = previous
                self.error = "Feedback was not saved: \(error.localizedDescription)"
            }
        }
    }
}
