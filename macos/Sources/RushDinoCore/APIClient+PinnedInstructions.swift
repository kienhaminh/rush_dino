import Foundation

extension APIClient {
    /// Every active pin, with whether it fits the delivery budget.
    public func pinnedInstructions() async throws -> PinnedInstructionList {
        try await get("/api/pinned-instructions")
    }
}
