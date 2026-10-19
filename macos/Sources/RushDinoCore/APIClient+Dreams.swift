import Foundation

extension APIClient {
    private func changePath(_ id: String, _ action: String) -> String {
        "/api/dreams/journal/\(Self.pathSegment(id))/\(action)"
    }

    /// The global dream journal with the records it names.
    public func dreamJournal() async throws -> DreamJournal {
        let journal: DreamJournalResponse = try await get("/api/dreams/journal?scope=global&limit=200")
        let records: DerivedRecordsResponse = try await get("/api/dreams/records?scope=global")
        return DreamJournal(changes: journal.changes, records: records.records)
    }

    /// Applies a proposal; the server refuses it when its record changed since.
    public func approveDreamChange(_ change: DreamChange) async throws {
        let expected: JSONValue = change.baseVersion.map { .number(Double($0)) } ?? .null
        try await send("POST", changePath(change.id, "approve"), body: .object(["expectedVersion": expected]))
    }

    public func rejectDreamChange(_ change: DreamChange, reason: DreamRejection) async throws {
        try await send("POST", changePath(change.id, "reject"), body: .object(["reason": .string(reason.rawValue)]))
    }

    /// Starts a global dream now.
    public func startDream() async throws {
        try await send("POST", "/api/dreams", body: .object(["scope": .string("global")]))
    }
}
