import AppKit
import RushDinoCore
import SwiftUI

/// Agents, Plans and Automations filled with pinned records, light and dark.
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

    let release = try planStore(selecting: 0)
    let waiting = try planStore(selecting: 2)

    let scenes: [(String, AnyView)] = [
        ("agents-grid", AnyView(RootView(store: team).defaultAppStorage(grid))),
        ("agents-list", AnyView(RootView(store: team).defaultAppStorage(list))),
        ("plans-node", AnyView(RootView(store: release))),
        ("plans-waiting", AnyView(RootView(store: waiting))),
        ("plans-list", AnyView(RootView(store: release).environment(\.planHubPreview, PlanHubPreview(tab: .plans, open: true)))),
        ("plans-criteria", AnyView(RootView(store: release).environment(\.planHubPreview, PlanHubPreview(tab: .criteria, open: true)))),
        ("plans-collapsed", AnyView(RootView(store: release).environment(\.planHubPreview, PlanHubPreview(tab: .node, open: false)))),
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

@MainActor
private func planStore(selecting index: Int) throws -> AppStore {
    let store = try workspaceStore(.workspace(.plans))
    store.agents = try WorkspaceFixtures.team()
    let details = try WorkspaceFixtures.planDetails()
    store.plans = details.map(\.summary)
    store.selectedPlanID = details[index].planId
    store.planDetail = details[index]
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
    static func planDetails() throws -> [PlanDetail] {
        let conversation = ConversationSelection.desktopDefaultID
        func at(_ offset: TimeInterval) -> String {
            ISO8601DateFormatter().string(from: Date().addingTimeInterval(offset))
        }
        func node(
            _ id: String, agent: String, after: [String], takes: [String], makes: [String], limit: Int = 900,
            covers: [String] = []
        ) -> String {
            """
            {"id": "\(id)", "instructions": "Work through \(id).", "capability": "agent", "agentId": "\(agent)",
             "dependsOn": \(json(after)), "inputs": \(json(takes)), "outputs": \(json(makes)),
             "timeoutSeconds": \(limit), "maxAttempts": 2, "covers": \(json(covers))}
            """
        }
        func attempt(_ id: String, _ status: String, from start: TimeInterval, to end: TimeInterval? = nil, output: String? = nil, error: String? = nil) -> String {
            """
            {"attemptId": "att-\(id)", "revisionId": "rev-3", "nodeId": "\(id)", "ordinal": 1, "status": "\(status)",
             "startedAt": "\(at(start))"\(end.map { ", \"completedAt\": \"\(at($0))\"" } ?? "")\(output.map { ", \"output\": \"\($0)\"" } ?? "")\(error.map { ", \"error\": \"\($0)\"" } ?? "")}
            """
        }
        func plan(
            _ id: String, _ objective: String, state: String, reason: String? = nil, criteria: [String], specs: String,
            nodes: [String], attempts: [String], actions: [String]
        ) throws -> PlanDetail {
            try decode("""
            {"planId": "\(id)", "objective": "\(objective)", "state": "\(state)"\(reason.map { ", \"reason\": \"\($0)\"" } ?? ""),
             "planVersion": 3, "revisionId": "rev-3", "conversationId": "\(conversation)",
             "createdAt": "\(at(-3600))", "updatedAt": "\(at(-30))",
             "graph": {"schemaVersion": 2, "objective": "\(objective)", "criteria": \(json(criteria)), "maxConcurrency": 3,
               "specs": \(specs), "nodes": [\(nodes.joined(separator: ","))]},
             "attempts": [\(attempts.joined(separator: ","))], "availableActions": \(json(actions))}
            """)
        }
        let specs = """
        [{"slug": "release-readiness", "revision": 4}, {"slug": "recovery-guide", "revision": 2}, {"slug": "macos-workspace", "revision": 5}]
        """
        let release = try plan(
            "plan-release", "Prepare the release checklist and macOS appearance review", state: "running",
            criteria: ["Release notes match the shipped behavior", "Database recovery steps are verified", "Light and dark macOS pages remain readable"],
            specs: specs,
            nodes: [
                node("scope", agent: "stegosaurus", after: [], takes: [], makes: ["release_scope"], limit: 900),
                node("release-notes", agent: "kentrosaurus", after: ["scope"], takes: ["release_scope"], makes: ["reviewed_notes"], covers: ["release-readiness#AC-1"]),
                node("recovery-check", agent: "brontosaurus", after: ["scope"], takes: ["release_scope"], makes: ["recovery_report"], covers: ["recovery-guide#AC-2"]),
                node("appearance", agent: "tyrannosaurus", after: ["scope"], takes: ["release_scope"], makes: ["appearance_findings"], limit: 1200, covers: ["macos-workspace#AC-3"]),
                node("changelog", agent: "kentrosaurus", after: ["release-notes"], takes: ["reviewed_notes"], makes: ["changelog_draft"], limit: 600),
                node("screenshots", agent: "brachiosaurus", after: ["appearance"], takes: ["appearance_findings"], makes: ["screenshot_set"], limit: 600),
                node("final-gate", agent: "tyrannosaurus", after: ["changelog", "recovery-check", "screenshots"],
                     takes: ["changelog_draft", "recovery_report", "screenshot_set"], makes: ["release_verdict"],
                     covers: ["release-readiness#AC-1", "recovery-guide#AC-2", "macos-workspace#AC-3"]),
            ],
            attempts: [
                attempt("scope", "completed", from: -300, to: -258, output: "Release candidate 0.9.2 and 3 Specs collected."),
                attempt("release-notes", "completed", from: -250, to: -182, output: "Two claims need a fix."),
                attempt("recovery-check", "running", from: -48),
                attempt("appearance", "running", from: -31),
                attempt("changelog", "running", from: -12),
            ],
            actions: ["pause", "cancel", "revise"]
        )
        let finished = try plan(
            "plan-audit", "Audit setup and recovery documentation", state: "completed",
            criteria: ["Setup guide matches a clean install"], specs: "[]",
            nodes: [node("setup-audit", agent: "kentrosaurus", after: [], takes: [], makes: ["setup_findings"])],
            attempts: [attempt("setup-audit", "completed", from: -3000, to: -2900)], actions: ["retry", "revise"]
        )
        let waiting = try plan(
            "plan-rollback", "Verify the database migration rollback notes", state: "waiting_for_input",
            criteria: ["Rollback notes are safe to follow", "Operator confirmed the rollback scope"], specs: "[]",
            nodes: [
                node("collect-notes", agent: "stegosaurus", after: [], takes: [], makes: ["migration_notes"], limit: 600),
                node("dry-run", agent: "brontosaurus", after: ["collect-notes"], takes: ["migration_notes"], makes: ["dry_run_log"]),
                node("check-backups", agent: "brachiosaurus", after: ["collect-notes"], takes: ["migration_notes"], makes: ["backup_report"], limit: 600),
                node("confirm-scope", agent: "kentrosaurus", after: ["dry-run", "check-backups"], takes: ["dry_run_log", "backup_report"], makes: ["approved_scope"]),
                node("verdict", agent: "tyrannosaurus", after: ["confirm-scope"], takes: ["approved_scope"], makes: ["rollback_verdict"], limit: 600),
            ],
            attempts: [
                attempt("collect-notes", "completed", from: -900, to: -873),
                attempt("dry-run", "completed", from: -870, to: -738),
                attempt("check-backups", "failed", from: -870, to: -820, error: "The backup volume is not mounted."),
                attempt("confirm-scope", "waiting_for_input", from: -700),
            ],
            actions: ["resume", "cancel", "revise"]
        )
        return [release, finished, waiting]
    }

    static func team() throws -> [AgentSummary] {
        try decode("""
        [
          {"id": "pm-rushdino", "name": "RushDino PM", "emoji": "🦖", "workspace": "", "tools": "read, plan, delegate",
           "description": "Drives the RushDino conversation: splits requests, delegates to teammates, and builds Plans.",
           "inboxEnabled": true, "dataCapable": false, "projectId": "rushdino", "projectName": "RushDino", "teamRole": "pm"},
          {"id": "kentrosaurus", "name": "Kentrosaurus", "emoji": "🦕", "workspace": "", "tools": "read, write, grep",
           "description": "Keeps release notes, checklists, and operator guidance aligned with shipped behavior.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "brontosaurus", "name": "Brontosaurus", "emoji": "🦕", "workspace": "", "tools": "read, grep, bash",
           "description": "Reviews migrations, process boundaries, and recovery behavior before a release.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "brachiosaurus", "name": "Brachiosaurus", "emoji": "🦕", "workspace": "", "tools": "read, write, bash",
           "description": "Implements focused changes and keeps the workspace ready to run.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "stegosaurus", "name": "Stegosaurus", "emoji": "🦕", "workspace": "", "tools": "web_search, web_fetch",
           "description": "Finds reliable sources and turns them into useful project context.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "tyrannosaurus", "name": "Tyrannosaurus", "emoji": "🦖", "workspace": "", "tools": "read, grep, bash",
           "description": "Checks the finished work, catches regressions, and verifies outcomes.",
           "inboxEnabled": true, "dataCapable": false,
           "consecutiveFailures": 3, "failingRunIds": ["run-1", "run-2", "run-3"],
           "pausedReason": "\(PauseReason.autoPausedFailures)", "pausedAt": "2026-09-28T07:55:00Z"},
          {"id": "triceratops", "name": "Triceratops", "emoji": "🦕", "workspace": "", "tools": "read, query",
           "description": "Explores datasets and explains the signals behind the numbers.",
           "inboxEnabled": true, "dataCapable": true}
        ]
        """)
    }
}

private func decode<T: Decodable>(_ json: String) throws -> T {
    try JSONDecoder().decode(T.self, from: Data(json.utf8))
}

private func json(_ values: [String]) -> String {
    "[" + values.map { "\"\($0)\"" }.joined(separator: ", ") + "]"
}
