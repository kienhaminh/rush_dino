import Foundation

public struct EpochRetentionReport: Decodable, Sendable {
    public let retentionDays: Int
    public let epochsEligible: Int
    public let historyEntriesEligible: Int
    public let epochsDeleted: Int
    public let historyEntriesDeleted: Int
    public let status: EpochRetentionStatus
    public let lastCleanup: EpochRetentionCleanup?
}

public struct EpochRetentionStatus: Decodable, Sendable {
    public let totalEpochs: Int
    public let protectedEpochs: Int
    public let eligibleEpochs: Int
    public let totalHistoryEntries: Int
    public let eligibleHistoryEntries: Int
    public let snapshotBytes: Int
    public let eligibleSnapshotBytes: Int
    public let checkedAt: String
}

public struct EpochRetentionCleanup: Decodable, Sendable {
    public let completedAt: String
    public let retentionDays: Int
    public let epochsDeleted: Int
    public let historyEntriesDeleted: Int
    public let snapshotBytesDeleted: Int
}

extension APIClient {
    public func getEpochRetentionReport() async throws -> EpochRetentionReport {
        try await get("/api/epochs/retention")
    }

    public func cleanUpEpochsNow() async throws -> EpochRetentionReport {
        try await decode("POST", "/api/epochs/retention", body: .object([:]))
    }

    private func decode<T: Decodable>(_ method: String, _ path: String, body: JSONValue? = nil) async throws -> T {
        let value = try await send(method, path, body: body)
        return try JSONDecoder().decode(T.self, from: JSONEncoder().encode(value))
    }
}
