import AppKit
import RushDinoCore
import SwiftUI

/// Agents, Workflows and Automations filled with sample records, light and dark.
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

    let release = try workflowStore(selecting: 0)
    let waiting = try workflowStore(selecting: 2)

    let (jobs, runs) = try WorkspaceFixtures.automations()
    let automations = try workspaceStore(.workspace(.automations))
    automations.agents = try WorkspaceFixtures.team()
    automations.workflows = try WorkspaceFixtures.workflowDetails().map(\.summary)
    automations.cronJobs = jobs
    automations.limitsToday = try WorkspaceFixtures.limits(spent: 4.28)
    let gated = try workspaceStore(.workspace(.automations))
    gated.agents = automations.agents
    gated.cronJobs = jobs
    gated.killSwitch = KillSwitchState(engaged: true, changedBy: "operator:desktop", changedAt: nil)
    let capped = try workspaceStore(.workspace(.automations))
    capped.agents = automations.agents
    capped.cronJobs = jobs
    capped.limitsToday = try WorkspaceFixtures.limits(spent: 20)

    let scenes: [(String, AnyView)] = [
        ("agents-grid", AnyView(RootView(store: team).defaultAppStorage(grid))),
        ("agents-list", AnyView(RootView(store: team).defaultAppStorage(list))),
        ("workflows-node", AnyView(RootView(store: release))),
        ("workflows-waiting", AnyView(RootView(store: waiting))),
        ("workflows-list", AnyView(RootView(store: release).environment(\.workflowHubPreview, WorkflowHubPreview(tab: .workflows, open: true)))),
        ("workflows-criteria", AnyView(RootView(store: release).environment(\.workflowHubPreview, WorkflowHubPreview(tab: .criteria, open: true)))),
        ("workflows-collapsed", AnyView(RootView(store: release).environment(\.workflowHubPreview, WorkflowHubPreview(tab: .node, open: false)))),
        ("automations-attention", AnyView(RootView(store: automations).environment(\.automationsPreview, AutomationsPreview(runs: runs, selectedID: "au-deps")))),
        ("automations-workflow", AnyView(RootView(store: automations).environment(\.automationsPreview, AutomationsPreview(runs: runs, selectedID: "au-audit")))),
        ("automations-agent-paused", AnyView(RootView(store: automations).environment(\.automationsPreview, AutomationsPreview(runs: runs, selectedID: "au-change")))),
        ("automations-cap", AnyView(RootView(store: capped).environment(\.automationsPreview, AutomationsPreview(runs: runs, selectedID: "au-digest")))),
        ("automations-master-off", AnyView(RootView(store: gated).environment(\.automationsPreview, AutomationsPreview(runs: runs, selectedID: "au-digest")))),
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
private func workflowStore(selecting index: Int) throws -> AppStore {
    let store = try workspaceStore(.workspace(.workflows))
    store.agents = try WorkspaceFixtures.team()
    let details = try WorkspaceFixtures.workflowDetails()
    store.workflows = details.map(\.summary)
    store.selectedWorkflowID = details[index].workflowId
    store.workflowDetail = details[index]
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
    static func workflowDetails() throws -> [WorkflowDetail] {
        let conversation = ConversationSelection.desktopDefaultID
        func at(_ offset: TimeInterval) -> String {
            ServerDate.string(from: Date().addingTimeInterval(offset))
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
        func workflow(
            _ id: String, _ objective: String, state: String, reason: String? = nil, criteria: [String], specs: String,
            nodes: [String], attempts: [String], actions: [String]
        ) throws -> WorkflowDetail {
            try decode("""
            {"workflowId": "\(id)", "objective": "\(objective)", "state": "\(state)"\(reason.map { ", \"reason\": \"\($0)\"" } ?? ""),
             "workflowVersion": 3, "revisionId": "rev-3", "conversationId": "\(conversation)",
             "createdAt": "\(at(-3600))", "updatedAt": "\(at(-30))",
             "graph": {"schemaVersion": 2, "objective": "\(objective)", "criteria": \(json(criteria)), "maxConcurrency": 3,
               "specs": \(specs), "nodes": [\(nodes.joined(separator: ","))]},
             "attempts": [\(attempts.joined(separator: ","))], "availableActions": \(json(actions))}
            """)
        }
        let specs = """
        [{"slug": "release-readiness", "revision": 4}, {"slug": "recovery-guide", "revision": 2}, {"slug": "macos-workspace", "revision": 5}]
        """
        let release = try workflow(
            "workflow-release", "Prepare the release checklist and macOS appearance review", state: "running",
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
        let finished = try workflow(
            "workflow-audit", "Audit setup and recovery documentation", state: "completed",
            criteria: ["Setup guide matches a clean install"], specs: "[]",
            nodes: [node("setup-audit", agent: "kentrosaurus", after: [], takes: [], makes: ["setup_findings"])],
            attempts: [attempt("setup-audit", "completed", from: -3000, to: -2900)], actions: ["retry", "revise"]
        )
        let waiting = try workflow(
            "workflow-rollback", "Verify the database migration rollback notes", state: "waiting_for_input",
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

    static func limits(spent: Double) throws -> LimitsToday {
        try decode("""
        {"day": "2026-10-03", "spentUsd": \(spent), "heldUsd": 0, "usedUsd": \(spent),
         "caps": [{"scope": "global", "usedUsd": \(spent), "capUsd": 20, "usdExceeded": \(spent >= 20), "exceeded": \(spent >= 20)}]}
        """)
    }

    static func automations() throws -> ([CronJob], [String: [CronRun]]) {
        func at(_ offset: TimeInterval) -> String {
            ServerDate.string(from: Date().addingTimeInterval(offset))
        }
        func quoted(_ text: String?) -> String { text.map { "\"\($0)\"" } ?? "null" }
        let day: TimeInterval = 86_400
        func job(
            _ id: String, _ name: String, _ description: String, expr: String, enabled: Bool,
            state: String = "active", next: TimeInterval? = nil, last: TimeInterval? = nil, error: String? = nil,
            target: String, health: String = ""
        ) -> String {
            """
            {"id": "\(id)", "name": "\(name)", "description": "\(description)",
             "schedule": {"kind": "cron", "expr": "\(expr)"}, "timezone": "Asia/Seoul", "target": \(target),
             "enabled": \(enabled), "reentrant": false, "state": "\(state)",
             "lastRunAt": \(quoted(last.map(at))), "nextRunAt": \(quoted(next.map(at))), "lastError": \(quoted(error))\(health)}
            """
        }
        func agent(_ id: String, _ message: String) -> String {
            "{\"kind\": \"agent_turn\", \"message\": \"\(message)\", \"agent_id\": \"\(id)\"}"
        }
        let jobs: [CronJob] = try decode("""
        [
          \(job("au-deps", "Dependency health check", "Checks dependency advisories and outdated crates, then reports anything that needs an upgrade.",
                expr: "0 10 * * 1", enabled: false, state: "error", next: 2 * day, last: -4 * day,
                error: "A network timeout interrupted the last check.",
                target: agent("brontosaurus", "Check dependency advisories and outdated crates for RushDino and report anything that needs an upgrade."),
                health: ", \"consecutiveFailures\": 3, \"failingRunIds\": [\"run-deps-203\", \"run-deps-204\", \"run-deps-205\"], \"pausedReason\": \"\(PauseReason.autoPausedFailures)\", \"pausedAt\": \"\(at(-4 * day))\"")),
          \(job("au-digest", "Morning release digest", "Summarizes overnight changes, open decisions and release blockers.",
                expr: "0 9 * * 1-5", enabled: true, next: 2 * day, last: -day,
                target: agent("pm-rushdino", "Summarize overnight changes, open decisions and release blockers for RushDino."))),
          \(job("au-audit", "Nightly documentation audit", "Checks the setup and recovery guides against the latest Specs and publishes the findings to the Library.",
                expr: "0 2 * * *", enabled: true, next: 8 * 3600, last: -16 * 3600,
                target: "{\"kind\": \"workflow_run\", \"workflow_id\": \"workflow-audit\", \"input\": \"Check the setup and recovery guides against the latest Specs.\"}")),
          \(job("au-metrics", "Weekly metrics summary", "Summarizes the week’s usage, cost and failures from Metrics and flags anything unusual.",
                expr: "0 18 * * 5", enabled: true, state: "running", next: 7 * day, last: -300,
                target: agent("pm-rushdino", "Summarize this week’s usage, cost and failures from Metrics, and flag anything unusual."))),
          \(job("au-stale", "Stale branch reminder", "Lists branches with no commits for 14 days and reminds you to merge or delete them.",
                expr: "0 15 * * 3", enabled: false, state: "paused", next: 4 * day, last: -10 * day,
                target: agent("brachiosaurus", "List branches with no commits for 14 days and remind me to merge or delete them."),
                health: ", \"pausedReason\": \"\(PauseReason.paused)\", \"pausedAt\": \"\(at(-5 * day))\"")),
          \(job("au-change", "Daily changelog draft", "Drafts the changelog entry for everything merged today.",
                expr: "30 17 * * 1-5", enabled: false, state: "paused", next: 2 * day, last: -2 * day,
                target: agent("kentrosaurus", "Draft the changelog entry for everything merged today."),
                health: ", \"pausedReason\": \"\(PauseReason.agentPaused)\", \"pausedAt\": \"\(at(-2 * day))\""))
        ]
        """)
        func run(
            _ job: String, _ n: Int, _ status: String, ago: TimeInterval, took: TimeInterval = 60, summary: String,
            error: String? = nil, conversation: Bool = true, workflow: String? = nil
        ) -> String {
            """
            {"id": "run-\(job)-\(n)", "jobId": "\(job)", "status": "\(status)", "triggerKind": "scheduled",
             "summary": "\(summary)", "error": \(quoted(error)),
             "sessionId": \(quoted(conversation ? ConversationSelection.desktopDefaultID : nil)), "workflowId": \(quoted(workflow)),
             "startedAt": "\(at(-ago))", "completedAt": \(quoted(status == "running" ? nil : at(-ago + took))),
             "createdAt": "\(at(-ago))"}
            """
        }
        func runs(_ rows: [String]) throws -> [CronRun] { try decode("[" + rows.joined(separator: ",") + "]") }
        return (jobs, [
            "au-deps": try runs([
                run("au-deps", 5, "error", ago: 4 * day, took: 30, summary: "Failed", error: "A network timeout interrupted the last check."),
                run("au-deps", 4, "error", ago: 11 * day, took: 30, summary: "Failed", error: "A network timeout interrupted the check."),
                run("au-deps", 3, "error", ago: 18 * day, took: 31, summary: "Failed", error: "The advisory feed did not respond."),
                run("au-deps", 2, "ok", ago: 25 * day, took: 64, summary: "2 crates are behind by a minor version; no advisories."),
                run("au-deps", 1, "ok", ago: 32 * day, took: 58, summary: "No advisories and nothing outdated."),
            ]),
            "au-digest": try runs([
                run("au-digest", 4, "ok", ago: day, took: 72, summary: "Posted the digest: 3 open decisions, 1 release blocker."),
                run("au-digest", 3, "ok", ago: 2 * day, took: 65, summary: "Posted the digest: 2 open decisions, no blockers."),
                run("au-digest", 2, "blocked", ago: 3 * day, took: 0, summary: "Skipped: the global daily cap was reached.", conversation: false),
                run("au-digest", 1, "ok", ago: 4 * day, took: 62, summary: "Posted the digest: 2 open decisions."),
            ]),
            "au-audit": try runs([
                run("au-audit", 3, "ok", ago: 16 * 3600, took: 156, summary: "Audit report published: 3 findings, 1 high.", conversation: false, workflow: "workflow-audit"),
                run("au-audit", 2, "ok", ago: 40 * 3600, took: 149, summary: "Audit report published: 2 findings.", conversation: false, workflow: "workflow-audit"),
                run("au-audit", 1, "ok", ago: 64 * 3600, took: 161, summary: "Audit report published: 3 findings.", conversation: false, workflow: "workflow-audit"),
            ]),
            "au-metrics": try runs([
                run("au-metrics", 2, "running", ago: 300, summary: "Running…"),
                run("au-metrics", 1, "ok", ago: 7 * day, took: 41, summary: "Cost was 12% lower than the week before; 3 failed runs, all timeouts."),
            ]),
            "au-stale": try runs([
                run("au-stale", 2, "ok", ago: 10 * day, took: 52, summary: "4 stale branches listed."),
                run("au-stale", 1, "ok", ago: 17 * day, took: 47, summary: "2 stale branches listed."),
            ]),
            "au-change": try runs([
                run("au-change", 3, "blocked", ago: 2 * day, took: 0, summary: "Blocked: Kentrosaurus is paused.", conversation: false),
                run("au-change", 2, "ok", ago: 3 * day, took: 82, summary: "Drafted 6 changelog entries."),
                run("au-change", 1, "ok", ago: 4 * day, took: 78, summary: "Drafted 4 changelog entries."),
            ]),
        ])
    }

    static func team() throws -> [AgentSummary] {
        try decode("""
        [
          {"id": "pm-rushdino", "name": "RushDino PM", "emoji": "🦖", "workspace": "", "tools": "read, workflow, delegate",
           "description": "Drives the RushDino conversation: splits requests, delegates to teammates, and builds Workflows.",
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
