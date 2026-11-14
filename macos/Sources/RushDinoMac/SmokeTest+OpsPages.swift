import AppKit
import RushDinoCore
import SwiftUI

/// Machine and Metrics pages filled with pinned records, light and dark.
@MainActor
func renderOpsScenes(_ output: URL) throws {
    let schemes: [(String, ColorScheme, NSAppearance.Name)] = [("dark", .dark, .darkAqua), ("light", .light, .aqua)]
    let machine = OpsFixtures.store()
    machine.selection = .workspace(.machine)
    machine.machineStatus = try OpsFixtures.machineStatus()
    machine.lastCleanup = try OpsFixtures.cleanupResult()
    machine.diskUsage = try OpsFixtures.diskUsage()
    for (name, scheme, appearance) in schemes {
        for (scene, section) in [("overview", MachineView.Section.overview), ("disk", .disk)] {
            try snapshot(
                RootView(store: machine).environment(\.machinePreviewSection, section).environment(\.colorScheme, scheme),
                appearance: appearance, size: OpsFixtures.pageSize,
                to: output.appendingPathComponent("ops-machine-\(scene)-\(name).png")
            )
        }
    }
    try renderMetricsScenes(output, schemes: schemes)
}

/// Records for the ops scenes, decoded from the wire format.
enum OpsFixtures {
    static let pageSize = NSSize(width: 1180, height: 780)

    @MainActor static func store() -> AppStore {
        let store = AppStore()
        store.launching = false
        store.booted = true
        store.agentChatVisible = false
        store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
        store.conversations = (try? SeedFixtures.conversations()) ?? []
        return store
    }

    static func machineStatus() throws -> MachineStatus {
        try decode("""
        {"collectedAt": "2026-10-01T09:03:12Z",
         "host": {"os": "macos", "cores": 10, "loadAverage": [2.1, 2.4, 2.6], "uptimeSecs": 345600},
         "memory": {"totalBytes": 36898078720, "usedBytes": 20772229120},
         "disk": {"path": "/", "totalBytes": 1000000000000, "availableBytes": 412320000000},
         "processes": {
           "topCpu": [
             {"pid": 4121, "name": "swift-frontend", "cpuPercent": 34.8, "memoryBytes": 1986000000},
             {"pid": 812, "name": "Xcode", "cpuPercent": 12.4, "memoryBytes": 2880000000},
             {"pid": 311, "name": "WindowServer", "cpuPercent": 6.2, "memoryBytes": 640000000}],
           "topMemory": [
             {"pid": 812, "name": "Xcode", "cpuPercent": 12.4, "memoryBytes": 2880000000},
             {"pid": 4121, "name": "swift-frontend", "cpuPercent": 34.8, "memoryBytes": 1986000000},
             {"pid": 903, "name": "Google Chrome", "cpuPercent": 3.1, "memoryBytes": 1730000000}]},
         "cleanupTargets": [
           {"id": "xcode-derived-data", "label": "Xcode Derived Data", "path": "~/Library/Developer/Xcode/DerivedData",
            "description": "Build intermediates from older app versions.", "state": "ok", "reason": null,
            "sizeBytes": 9220000000, "entries": 12,
            "largest": [{"name": "RushDino-abc123", "sizeBytes": 3750000000}, {"name": "GraphFlow-def456", "sizeBytes": 2310000000}]},
           {"id": "swiftpm-cache", "label": "Swift Package Cache", "path": "~/Library/Caches/org.swift.swiftpm",
            "description": "Downloaded package sources and build metadata.", "state": "partial",
            "reason": "Some active build locks prevent cleanup.", "sizeBytes": 1730000000, "entries": 6,
            "largest": [{"name": "checkouts", "sizeBytes": 1300000000}, {"name": "repositories", "sizeBytes": 432000000}]}]}
        """)
    }

    static func cleanupResult() throws -> CleanupResult {
        try decode("""
        {"targetId": "npm-cache", "freedBytes": 1840000000, "removedEntries": 2310, "failedEntries": 0, "errors": []}
        """)
    }

    static func diskUsage() throws -> DiskUsageListing {
        try decode("""
        {"scan": {"state": "finished", "root": "/", "startedAt": "2026-10-01T09:00:02Z",
                  "finishedAt": "2026-10-01T09:02:14Z", "entries": 1648212, "bytes": 502100000000,
                  "unreadable": 14, "error": null},
         "path": "/", "sizeBytes": 502100000000, "items": 1648212, "unaccountedBytes": 85580000000,
         "children": [
           {"name": "Users", "kind": "dir", "sizeBytes": 387300000000, "items": 1204331},
           {"name": "Applications", "kind": "dir", "sizeBytes": 63700000000, "items": 88120},
           {"name": "Library", "kind": "dir", "sizeBytes": 38400000000, "items": 210004},
           {"name": "private", "kind": "dir", "sizeBytes": 31600000000, "items": 98114},
           {"name": "System", "kind": "dir", "sizeBytes": 31200000000, "items": 45002},
           {"name": "", "kind": "group", "sizeBytes": 1200000000, "items": 2641}]}
        """)
    }

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
