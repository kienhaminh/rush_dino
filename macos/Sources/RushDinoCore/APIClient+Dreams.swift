import Foundation

extension APIClient {
    /// The global dream journal with the records it names.
    public func dreamJournal() async throws -> DreamJournal {
        let journal: DreamJournalResponse = try await get("/api/dreams/journal?scope=global&limit=200")
        let records: DerivedRecordsResponse = try await get("/api/dreams/records?scope=global")
        return DreamJournal(changes: journal.changes, records: records.records)
    }

    /// The newest global dreams, newest first.
    public func dreamRuns() async throws -> [DreamRun] {
        let recent: DreamRunList = try await get("/api/dreams?scope=global&limit=10")
        return recent.runs
    }
}

/// A dream as the approval notification reads it.
public struct DreamRun: Decodable, Hashable, Sendable {
    public let id: String
    public let status: String
    /// Proposals it left waiting for the operator.
    public let approvals: Int?
    /// When it notified the operator of them; at most once per dream.
    public let notifiedAt: String?
}

private struct DreamRunList: Decodable {
    let runs: [DreamRun]
}
