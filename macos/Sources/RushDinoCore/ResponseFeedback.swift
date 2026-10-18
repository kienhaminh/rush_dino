import Foundation

/// A 👍 or 👎 on one assistant response.
public enum ResponseRating: String, Codable, Hashable, Sendable {
    case up, down
}

/// The body of `POST /api/conversations/:id/messages/:message_id/feedback`.
public struct ResponseFeedback: Encodable, Hashable, Sendable {
    public let rating: ResponseRating?
    public let correction: String?

    /// Nil when there is neither a rating nor a correction; a blank correction is left out.
    public init?(rating: ResponseRating?, correction: String?) {
        let trimmed = correction?.trimmingCharacters(in: .whitespacesAndNewlines)
        let correction = trimmed?.isEmpty == false ? trimmed : nil
        guard rating != nil || correction != nil else { return nil }
        self.rating = rating
        self.correction = correction
    }

    /// Why the server would refuse this correction, or nil when it can be sent.
    public static func correctionProblem(_ correction: String) -> String? {
        let length = correction.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.count
        return length > maxCorrectionLength ? "A correction can be at most \(maxCorrectionLength) characters." : nil
    }

    /// The server's limit, counted in Unicode scalars as it counts them.
    static let maxCorrectionLength = 4000
}
