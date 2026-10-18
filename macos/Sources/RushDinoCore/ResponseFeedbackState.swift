import Foundation
import Observation

/// What the app has reported about displayed replies: each seen once per launch, and the
/// rating the user gave, shown at once and rolled back if the server refuses it.
@MainActor
@Observable
public final class ResponseFeedbackState {
    public private(set) var ratings: [String: ResponseRating] = [:]
    @ObservationIgnored private var reportedSeen: Set<String> = []

    public init() {}

    /// Sends one seen report per reply; after a failed send the next display retries.
    public func reportSeen(_ messageID: String, send: () async throws -> Void) async {
        guard reportedSeen.insert(messageID).inserted else { return }
        do {
            try await send()
        } catch {
            reportedSeen.remove(messageID)
        }
    }

    /// Shows `rating` at once; when the send fails the previous rating returns and the error is
    /// rethrown.
    public func rate(_ messageID: String, _ rating: ResponseRating, send: () async throws -> Void) async throws {
        let previous = ratings[messageID]
        ratings[messageID] = rating
        do {
            try await send()
        } catch {
            ratings[messageID] = previous
            throw error
        }
    }
}
