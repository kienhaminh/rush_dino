import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func renderEpochRetentionArtifact() throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_RETENTION_ARTIFACT_DIR"] else { return }
    let directory = URL(fileURLWithPath: path, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    struct Artifact: Decodable {
        let disabledPreview: EpochRetentionReport
        let preview: EpochRetentionReport
        let cleanup: EpochRetentionReport
    }
    let artifact = try JSONDecoder().decode(Artifact.self, from: Data(
        contentsOf: directory.appendingPathComponent("epoch-retention.json")))
    for (stateName, report) in [
        ("disabled", artifact.disabledPreview), ("before", artifact.preview), ("after", artifact.cleanup),
    ] {
        let store = AppStore()
        store.launching = false
        store.settings = SettingsData(config: .object([
            "prompt": .object(["epoch_retention_days": .number(Double(report.retentionDays))])
        ]), credentials: .object([:]))
        store.epochRetentionReport = report
        store.epochRetentionStale = false
        for (name, scheme, appearance) in [
            ("dark", ColorScheme.dark, NSAppearance.Name.darkAqua),
            ("light", ColorScheme.light, NSAppearance.Name.aqua),
        ] {
            let root = EpochRetentionSettingsView(store: store)
                .padding(24).frame(width: 928)
                .background(Theme.canvas).foregroundStyle(Theme.text)
                .tint(Theme.accent).controlKit().environment(\.colorScheme, scheme)
                .transaction { $0.disablesAnimations = true }
            try snapshot(root, appearance: appearance, size: nil,
                         to: directory.appendingPathComponent("epoch-retention-\(stateName).\(name).png"))
        }
    }
    print("smoke: Epoch retention settings rendered to \(path)")
}

@MainActor
func epochRetentionRoundTrip(_ api: APIClient) async throws {
    try await api.setEpochRetentionDays(45)
    let before = try await api.getEpochRetentionReport()
    let cleaned = try await api.cleanUpEpochsNow()
    guard cleaned.status.totalEpochs == before.status.totalEpochs - cleaned.epochsDeleted,
          cleaned.status.eligibleEpochs == 0,
          cleaned.status.eligibleHistoryEntries == 0,
          cleaned.lastCleanup?.epochsDeleted == cleaned.epochsDeleted else {
        throw APIError(message: "retention: cleanup did not return current statistics")
    }
    let reloaded = try await api.getEpochRetentionReport()
    guard reloaded.lastCleanup?.completedAt == cleaned.lastCleanup?.completedAt else {
        throw APIError(message: "retention: last cleanup was not retained")
    }
    try await api.setEpochRetentionDays(0)
    let disabled = try await api.cleanUpEpochsNow()
    guard disabled.epochsDeleted == 0,
          disabled.lastCleanup?.completedAt == cleaned.lastCleanup?.completedAt else {
        throw APIError(message: "retention: disabled cleanup changed history")
    }
    let store = AppStore()
    store.api = api
    guard await store.refreshEpochRetentionReport(), !store.epochRetentionStale else {
        throw APIError(message: "retention: Settings did not load status")
    }
    store.api = APIClient(baseURL: api.baseURL, secretHex: String(repeating: "0", count: 64))
    guard !(await store.refreshEpochRetentionReport()), store.epochRetentionStale,
          store.epochRetentionError != nil, !(await store.cleanUpEpochsNow()) else {
        throw APIError(message: "retention: failed refresh allowed cleanup")
    }
    store.api = api
    guard await store.refreshEpochRetentionReport(), !store.epochRetentionStale,
          store.epochRetentionError == nil else {
        throw APIError(message: "retention: Settings could not recover from a failed refresh")
    }
    print("smoke: manual epoch cleanup returned current statistics, persisted its result, and Settings recovered from refresh failure")
}
