import AppKit
import RushDinoCore
import SwiftUI

/// Machine, Telegram and Metrics pages filled with pinned records, light and dark.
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
    try renderTelegramScenes(output, schemes: schemes)
    try renderMetricsScenes(output, schemes: schemes)
}

@MainActor
private func renderTelegramScenes(_ output: URL, schemes: [(String, ColorScheme, NSAppearance.Name)]) throws {
    let report = try channelMetricsScreenshotReport()
    let overview = OpsFixtures.store()
    overview.selection = .telegramChannel
    let connection = OpsFixtures.store()
    connection.selection = .telegramChannel
    connection.settings = SettingsData(
        config: try JSONDecoder().decode(JSONValue.self, from: Data(#"{"telegram":{"enabled":true,"allowed_user_ids":[482910337],"allowed_group_ids":[-1001234567890],"group_response_mode":"selective","group_cooldown_secs":60}}"#.utf8)),
        credentials: .object([CredentialKey.telegramBotToken.rawValue: .string("***")])
    )
    let history = OpsFixtures.store()
    history.conversations = try OpsFixtures.telegramConversations()
    history.selection = .telegramConversation("telegram-releases")
    for (name, scheme, appearance) in schemes {
        let tall = NSSize(width: 1180, height: 1480)
        try snapshot(
            RootView(store: overview).environment(\.telegramMetricsFixture, report).environment(\.colorScheme, scheme),
            appearance: appearance, size: tall, to: output.appendingPathComponent("ops-telegram-overview-\(name).png")
        )
        try snapshot(
            RootView(store: connection).environment(\.telegramChannelPreviewSection, .connection).environment(\.colorScheme, scheme),
            appearance: appearance, size: NSSize(width: 1180, height: 1100),
            to: output.appendingPathComponent("ops-telegram-connection-\(name).png")
        )
        try snapshot(
            RootView(store: history)
                .environment(\.telegramConversationFixture, try OpsFixtures.telegramMessages())
                .environment(\.colorScheme, scheme),
            appearance: appearance, size: OpsFixtures.pageSize, to: output.appendingPathComponent("ops-telegram-history-\(name).png")
        )
    }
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

    static func telegramConversations() throws -> [ConversationSummary] {
        try decode("""
        [{"id": "telegram-releases", "title": "RushDino team · Releases", "source": "telegram", "kind": "group"},
         {"id": "telegram-kien", "title": "Kien Ha", "source": "telegram", "kind": "private"}]
        """)
    }

    static func telegramMessages() throws -> [ChatMessage] {
        func user(_ id: String, _ time: String, _ sender: String, _ username: String, _ text: String, reply: Int? = nil) -> ChatMessage {
            let replyJSON = reply.map { #","reply_to":{"message_id":\#($0)}"# } ?? ""
            var message = ChatMessage(
                role: .user,
                content: #"{"chat":{"id":-1001234567890,"type":"supergroup","thread_id":7},"sender":{"id":482910337,"name":"\#(sender)","username":"\#(username)"}\#(replyJSON),"text":"\#(text)"}"#
            )
            message.id = id
            message.createdAt = time
            return message
        }
        func bot(_ id: String, _ time: String, _ text: String) -> ChatMessage {
            var message = ChatMessage(role: .assistant, content: text)
            message.id = id
            message.createdAt = time
            return message
        }
        return [
            user("m1", "2026-10-01T08:41:00Z", "Lan Pham", "lan.qa", "@rushdino_bot did the release candidate include the migration fix?"),
            bot("m2", "2026-10-01T08:41:20Z", "Yes. The migration note in the candidate matches the checklist."),
            user("m3", "2026-10-01T08:46:00Z", "Minh Tran", "minh_dev", "Can you also check the rollback notes before we cut it?", reply: 219),
            bot("m4", "2026-10-01T08:48:00Z", "The rollback notes still name the old schema version. I can compare them with the last rollback runbook if you want."),
        ]
    }

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
