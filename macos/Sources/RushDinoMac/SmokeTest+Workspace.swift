import AppKit
import RushDinoCore
import SwiftUI

/// Agents filled with sample records, light and dark.
@MainActor
func renderWorkspaceScenes(_ output: URL) throws {
    let suite = "workspace-smoke-\(UUID().uuidString)"
    guard let grid = UserDefaults(suiteName: suite), let list = UserDefaults(suiteName: suite + "-list") else {
        throw APIError(message: "pages: could not isolate view preferences")
    }
    defer {
        grid.removePersistentDomain(forName: suite)
        list.removePersistentDomain(forName: suite + "-list")
    }
    grid.set(HerdViewMode.grid.rawValue, forKey: HerdViewMode.storageKey)
    list.set(HerdViewMode.list.rawValue, forKey: HerdViewMode.storageKey)

    let team = try workspaceStore(.workspace(.agents))
    team.agents = try WorkspaceFixtures.team()

    let scenes: [(String, AnyView)] = [
        ("agents-grid", AnyView(RootView(store: team).defaultAppStorage(grid))),
        ("agents-list", AnyView(RootView(store: team).defaultAppStorage(list))),
    ]
    for scheme in WorkspaceScheme.all {
        for (name, view) in scenes {
            try snapshot(
                view.environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: workspaceSize,
                to: output.appendingPathComponent("workspace-\(name)-\(scheme.name).png")
            )
        }
    }
}

@MainActor
private func workspaceStore(_ selection: Selection) throws -> AppStore {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.agentChatVisible = false
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
    store.conversations = try SeedFixtures.conversations()
    store.selection = selection
    return store
}

private let workspaceSize = NSSize(width: 1180, height: 780)

private struct WorkspaceScheme {
    let name: String
    let colorScheme: ColorScheme
    let appearance: NSAppearance.Name

    static let all = [
        WorkspaceScheme(name: "dark", colorScheme: .dark, appearance: .darkAqua),
        WorkspaceScheme(name: "light", colorScheme: .light, appearance: .aqua),
    ]
}

enum WorkspaceFixtures {
    static func team() throws -> [AgentSummary] {
        try decode("""
        [
          {"id": "rex", "name": "Rex", "emoji": "🦖", "workspace": "", "tools": "read, write, agent_inbox", "claimTags": "PM",
           "description": "Recommends plans, teammates and checkpoints to Main.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "parasaur", "name": "Parasaur", "claimTags": "Writing", "emoji": "🦕", "workspace": "", "tools": "read, write, grep",
           "description": "Keeps release notes, checklists, and operator guidance aligned with shipped behavior.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "bronto", "name": "Bronto", "claimTags": "Planning", "emoji": "🦕", "workspace": "", "tools": "read, grep, bash",
           "description": "Plans migrations, process boundaries, and recovery checkpoints before a release.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "ankylo", "name": "Ankylo", "claimTags": "Code", "emoji": "🦕", "workspace": "", "tools": "read, write, bash",
           "description": "Implements focused changes and keeps the workspace ready to run.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "stego", "name": "Stego", "claimTags": "Research", "emoji": "🦕", "workspace": "", "tools": "web_search, web_fetch",
           "description": "Finds reliable sources and turns them into useful context.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "triceratops", "name": "Triceratops", "claimTags": "Review", "emoji": "🦖", "workspace": "", "tools": "read, grep, bash",
           "description": "Checks the finished work, catches regressions, and verifies outcomes.",
           "inboxEnabled": true, "dataCapable": false,
           "consecutiveFailures": 3, "failingRunIds": ["run-1", "run-2", "run-3"],
           "pausedReason": "\(PauseReason.autoPausedFailures)", "pausedAt": "2026-09-28T07:55:00Z"}
        ]
        """)
    }
}

private func decode<T: Decodable>(_ json: String) throws -> T {
    try JSONDecoder().decode(T.self, from: Data(json.utf8))
}

