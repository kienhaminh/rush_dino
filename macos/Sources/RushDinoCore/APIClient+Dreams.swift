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

    /// Reverses an applied change; the server refuses it when a record changed since.
    public func undoDreamChange(_ change: DreamChange, reason: DreamRejection) async throws {
        try await send("POST", changePath(change.id, "undo"), body: .object(["reason": .string(reason.rawValue)]))
    }

    /// The newest global dreams, newest first.
    public func dreamRuns() async throws -> [DreamRun] {
        let recent: DreamRunList = try await get("/api/dreams?scope=global&limit=10")
        return recent.runs
    }

    /// Starts a global dream now and returns its id to follow; while one is already running,
    /// returns that one's.
    public func startDream() async throws -> String? {
        do {
            let started = try await send("POST", "/api/dreams", body: .object(["scope": .string("global")]))
            return started["run"]?["id"]?.stringValue
        } catch let error as APIError where error.statusCode == 409 {
            let recent: DreamRunsResponse = try await get("/api/dreams?scope=global&limit=5")
            return recent.runs.first { $0.status == "running" }?.id
        }
    }

    /// Whether dream `id` is still running.
    public func isDreamRunning(_ id: String) async throws -> Bool {
        let run: DreamRunState = try await get("/api/dreams/\(Self.pathSegment(id))")
        return run.status == "running"
    }
}

private struct DreamRunState: Decodable {
    let id: String
    let status: String
}

private struct DreamRunsResponse: Decodable {
    let runs: [DreamRunState]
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
