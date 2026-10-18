import Foundation

extension APIClient {
    private func pinPath(_ id: String) -> String {
        "/api/pinned-instructions/\(Self.pathSegment(id))"
    }

    /// Every active pin, global and of each Project, with whether it fits the delivery budget.
    public func pinnedInstructions() async throws -> PinnedInstructionList {
        try await get("/api/pinned-instructions?scope=all")
    }

    /// Replaces a pin's text; the pin keeps its scope and attribute.
    public func editPinnedInstruction(id: String, text: String) async throws {
        try await send("PATCH", pinPath(id), body: .object(["text": .string(text)]))
    }

    /// Stops delivering a pin; only the user can.
    public func removePinnedInstruction(id: String) async throws {
        try await send("DELETE", pinPath(id))
    }
}
