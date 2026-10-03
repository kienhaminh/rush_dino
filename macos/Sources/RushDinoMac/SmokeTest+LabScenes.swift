import AppKit
import RushDinoCore
import SwiftUI

private let labSize = NSSize(width: 1180, height: 720)

private let labSchemes: [(name: String, scheme: ColorScheme, appearance: NSAppearance.Name)] = [
    ("dark", .dark, .darkAqua), ("light", .light, .aqua),
]

/// Experiments and Brain with pinned records, dark and light, to `output`.
@MainActor
func renderLabScenes(_ output: URL) throws {
    let finished = try experimentsStore()
    let running = try experimentsStore()
    running.experiments.running = try LabFixtures.running()
    running.experiments.selectedID = "exp-tone"
    running.experiments.view = try LabFixtures.toneExperiment()
    running.experiments.results = try LabFixtures.emptyResults(id: "exp-tone")

    let editor = try experimentsStore()
    let draft = VariantDraft(name: "Operator first copy")
    let editorView = VariantEditor(store: editor, draft: draft)
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .tint(Theme.accent)
        .controlKit()

    let brain = try brainStore()
    let memory = try LabFixtures.brainMemory()
    let facts = try LabFixtures.brainFacts()
    let brainScenes: [(String, BrainPreview)] = [
        ("brain-memory", BrainPreview(memory: memory, selectedPath: memory.memory.path)),
        ("brain-memory-draft", BrainPreview(memory: memory, selectedPath: memory.dailyFiles.first?.path)),
        ("brain-graph", BrainPreview(memory: memory, facts: facts, section: .graph, selectedFactID: "f1")),
        ("brain-graph-low", BrainPreview(memory: memory, facts: facts, section: .graph, selectedFactID: "f12", showsDetails: true)),
        ("brain-graph-entity", BrainPreview(memory: memory, facts: facts, section: .graph, selectedEntity: "RushDino")),
    ]

    for (name, scheme, appearance) in labSchemes {
        for (scene, preview) in brainScenes {
            let page = BrainView(store: brain, preview: preview)
                .frame(width: labSize.width - 240, height: labSize.height)
                .background(Theme.canvas)
                .foregroundStyle(Theme.text)
                .tint(Theme.accent)
                .controlKit()
            try snapshot(
                page.environment(\.colorScheme, scheme), appearance: appearance, size: NSSize(width: labSize.width - 240, height: labSize.height),
                to: output.appendingPathComponent("lab-\(scene)-\(name).png")
            )
        }
        for (scene, store) in [("experiments", finished), ("experiments-running", running)] {
            try snapshot(
                RootView(store: store).environment(\.colorScheme, scheme), appearance: appearance, size: labSize,
                to: output.appendingPathComponent("lab-\(scene)-\(name).png")
            )
        }
        try snapshot(
            editorView.environment(\.colorScheme, scheme), appearance: appearance, size: nil,
            to: output.appendingPathComponent("lab-variant-editor-\(name).png")
        )
    }
}

@MainActor
private func brainStore() throws -> AppStore {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
    store.selection = .workspace(.brain)
    let memory = try LabFixtures.brainMemory()
    if let note = memory.dailyFiles.first {
        store.brainDrafts[note.path] = note.content + "\n- Ask to confirm the rollback scope."
    }
    return store
}

@MainActor
private func experimentsStore() throws -> AppStore {
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
    store.selection = .workspace(.experiments)
    store.agentChatVisible = false
    let model = store.experiments
    model.list = try LabFixtures.experiments()
    model.summaries = [
        "exp-notes": .init(variants: 2, inputs: 2), "exp-tone": .init(variants: 3, inputs: 0),
        "exp-short": .init(variants: 1, inputs: 0),
    ]
    model.selectedID = "exp-notes"
    model.view = try LabFixtures.notesExperiment()
    model.results = try LabFixtures.notesResults()
    model.options = LabFixtures.options()
    model.experimentCap = try LabFixtures.experimentCap()
    model.verdicts["input-2"] = VerdictState(verdict: model.results?.inputs.last?.verdict)
    model.promotions["var-impact"] = try LabFixtures.pendingPromotion()
    return store
}

/// Pinned Experiments records for the seeded renders.
private enum LabFixtures {
    static func experiments() throws -> [Experiment] {
        try decode("""
        [
          {"id": "exp-notes", "name": "Concise release notes", "description": "Compare two release-note styles on the same project change.", "createdAt": "2026-09-28T08:00:00Z", "archivedAt": null},
          {"id": "exp-tone", "name": "Recovery guide tone", "description": "How the recovery guide should sound when an operator is under pressure.", "createdAt": "2026-09-28T08:10:00Z", "archivedAt": null},
          {"id": "exp-short", "name": "Shorter answers", "description": "Does a tighter main prompt keep the answers correct?", "createdAt": "2026-09-28T08:20:00Z", "archivedAt": null}
        ]
        """)
    }

    static func options() -> Experiments.Options {
        var options = Experiments.Options()
        options.skills = ["release-notes", "impact-summary", "doc-audit", "recovery-guide", "changelog"]
        options.tools = ["file_read", "file_write", "command", "web_fetch", "docs.search", "library.search"]
        options.agentPrompt = "# Main prompt"
        options.userPreferences = "# Preferences"
        return options
    }

    static func experimentCap() throws -> CapEntry {
        try decode("""
        {"scope": "experiment", "usedUsd": 0.12, "capUsd": 5.0, "usdExceeded": false,
         "usedTokens": 18000, "capTokens": null, "tokensExceeded": false, "exceeded": false}
        """)
    }

    private static func variant(_ id: String, _ name: String, skills: [String], tools: [String], total: Int, used: Bool) -> String {
        """
        {"id": "\(id)", "name": "\(name)", "digest": "d-\(id)", "epochId": "epoch-14",
         "spec": {"model": {"profileId": "p1", "model": "claude-sonnet-5"}, "prompt": {},
                  "skills": \(array(skills)), "tools": \(array(tools)), "agents": [],
                  "compaction": {"maxContextTokens": 200000, "threshold": 0.75, "keepRecent": 0.4}},
         "tokens": {"l1Static": 5200, "l2Slow": 2400, "l3Fast": 600, "skillIndex": 1900, "agentIndex": 700,
                    "toolDefinitions": 2480, "total": \(total)},
         "usedAt": \(used ? "\"2026-09-28T08:30:00Z\"" : "null"), "archivedAt": null, "createdAt": "2026-09-28T08:05:00Z"}
        """
    }

    private static func array(_ items: [String]) -> String {
        "[" + items.map { "\"\($0)\"" }.joined(separator: ",") + "]"
    }

    static func notesExperiment() throws -> ExperimentView {
        try decode("""
        {"id": "exp-notes", "name": "Concise release notes",
         "description": "Compare two release-note styles on the same project change.",
         "createdAt": "2026-09-28T08:00:00Z", "archivedAt": null,
         "variants": [
           \(variant("var-operator", "Operator first", skills: ["release-notes"], tools: ["file_read", "command"], total: 13280, used: true)),
           \(variant("var-impact", "Impact led", skills: ["impact-summary"], tools: ["file_read", "file_write", "command"], total: 13870, used: true))
         ]}
        """)
    }

    static func toneExperiment() throws -> ExperimentView {
        try decode("""
        {"id": "exp-tone", "name": "Recovery guide tone",
         "description": "How the recovery guide should sound when an operator is under pressure.",
         "createdAt": "2026-09-28T08:10:00Z", "archivedAt": null,
         "variants": [
           \(variant("var-plain", "Plain steps", skills: ["doc-audit"], tools: ["file_read", "command"], total: 13120, used: false)),
           \(variant("var-reassuring", "Reassuring", skills: ["recovery-guide"], tools: ["file_read", "command"], total: 13650, used: false)),
           \(variant("var-terse", "Terse checklist", skills: ["doc-audit"], tools: ["file_read"], total: 12980, used: false))
         ]}
        """)
    }

    static func emptyResults(id: String) throws -> ExperimentResults {
        try decode(#"{"experimentId": "\#(id)", "variants": [], "inputs": []}"#)
    }

    private static func trial(
        _ id: String, input: String, variant: String, index: Int, status: String = "completed", output: String? = nil,
        error: String? = nil, cost: Int, diff: String = "null"
    ) -> String {
        """
        {"id": "\(id)", "experimentId": "exp-notes", "inputId": "\(input)", "variantId": "\(variant)", "repeatIndex": \(index),
         "conversationId": "c-\(id)", "traceId": "tr-\(id)", "status": "\(status)",
         "output": \(output.map { "\"\($0)\"" } ?? "null"), "error": \(error.map { "\"\($0)\"" } ?? "null"),
         "createdAt": "2026-09-28T08:48:00Z", "startedAt": "2026-09-28T08:48:01Z", "finishedAt": "2026-09-28T08:48:06Z",
         "figures": {"calls": 3, "turns": 1, "toolCalls": 4, "failures": \(status == "failed" ? 1 : 0),
                     "tokens": {"prompt": 18200, "completion": 740, "cacheRead": 10800, "cacheWrite": 0},
                     "costMicroUsd": \(cost),
                     "tokensPerTurn": {"prompt": 18200, "completion": 740, "cacheRead": 10800, "cacheWrite": 0},
                     "cacheHitRate": 0.59, "costPerTurnMicroUsd": \(cost), "latencyP50Ms": 4400, "latencyP95Ms": 4800,
                     "llmIterationsPerTurn": 3, "toolCallsPerTurn": 4, "failureRate": 0,
                     "failureRateByClass": {}, "meanPromptBreakdown": {}, "sampleTraceIds": []},
         "durationMs": 4400, "diff": \(diff)}
        """
    }

    private static let releaseDiff = """
    {"filesChanged": 1, "linesAdded": 2, "linesRemoved": 1,
     "files": [{"path": "docs/releases/0.9.2.md", "kind": "modified", "binary": false, "linesAdded": 2, "linesRemoved": 1}],
     "excludedChanged": [], "applyPreview": null}
    """

    private static func variantResults(_ id: String, _ name: String, trials: [String]) -> String {
        """
        {"variantId": "\(id)", "name": "\(name)", "statusCounts": {}, "spread": {}, "trials": [\(trials.joined(separator: ","))]}
        """
    }

    static func notesResults() throws -> ExperimentResults {
        let first = """
        {"input": {"id": "input-1", "experimentId": "exp-notes", "input": "Rewrite the 0.9.2 release notes so an operator knows what changed and what to check first.", "projectId": null, "createdAt": "2026-09-27T08:20:00Z"},
         "verdict": null, "judgements": [],
         "variants": [
           \(variantResults("var-operator", "Operator first", trials: [
               trial("t1a", input: "input-1", variant: "var-operator", index: 0, output: "Start with the migration: 0042 adds the recovery journal, so confirm your backup before upgrading.", cost: 29100, diff: releaseDiff),
           ])),
           \(variantResults("var-impact", "Impact led", trials: [
               trial("t1b", input: "input-1", variant: "var-impact", index: 0, output: "Release 0.9.2 makes recovery safer: operators can now roll back a failed migration without losing data.", cost: 29700),
           ]))
         ]}
        """
        let second = """
        {"input": {"id": "input-2", "experimentId": "exp-notes", "input": "Write the operator-facing release summary for the new migration recovery flow.", "projectId": "rushdino", "createdAt": "2026-09-28T08:48:00Z"},
         "verdict": {"inputId": "input-2", "experimentId": "exp-notes", "winnerTrialId": "t2b", "winnerVariantId": "var-impact",
                     "tie": false, "rejectedTrialIds": ["t2c"], "note": "Clearer first step for the operator.", "decidedAt": "2026-09-28T09:00:00Z"},
         "judgements": [{"id": "j1", "inputId": "input-2", "profileId": "p1", "model": "claude-opus-5", "flag": null, "order": [],
                         "preferredTrialId": "t2b", "tie": false, "reason": "Names the first check an operator should make.",
                         "status": "completed", "error": null, "traceId": "tr-j1", "createdAt": "2026-09-28T09:01:00Z"}],
         "variants": [
           \(variantResults("var-operator", "Operator first", trials: [
               trial("t2a", input: "input-2", variant: "var-operator", index: 0, output: "RushDino now verifies database recovery notes before release. Operators can inspect the migration path, confirm the backup, and resume safely after a restart.", cost: 28600),
               trial("t2c", input: "input-2", variant: "var-operator", index: 1, output: "Before each release RushDino checks the database recovery notes. Operators can inspect the migration path, confirm the backup and resume safely after a restart.", cost: 28100),
           ])),
           \(variantResults("var-impact", "Impact led", trials: [
               trial("t2b", input: "input-2", variant: "var-impact", index: 0, output: "Operators can recover safely after a restart. RushDino checks the database migration path and backup before the release proceeds.", cost: 29100, diff: releaseDiff),
               trial("t2d", input: "input-2", variant: "var-impact", index: 1, status: "failed", error: "Stopped: the command timed out after 10 s.", cost: 11200),
           ]))
         ]}
        """
        return try decode("""
        {"experimentId": "exp-notes", "variants": [], "inputs": [\(first), \(second)]}
        """)
    }

    static func pendingPromotion() throws -> Promotion {
        try decode("""
        {"id": "promo-1", "experimentId": "exp-notes", "variantId": "var-impact", "tier": "high", "status": "pending",
         "changes": [{"kind": "agentPrompt"}, {"kind": "tools", "enable": [], "disable": ["web_fetch"]}],
         "verdictInputIds": ["input-2"], "createdAt": "2026-09-28T09:02:00Z", "liveDigest": null}
        """)
    }

    static func running() throws -> TrialsResponse {
        func item(_ id: String, _ variant: String, _ status: String) -> String {
            """
            {"id": "\(id)", "experimentId": "exp-tone", "inputId": "input-run", "variantId": "\(variant)", "repeatIndex": 0,
             "conversationId": "c-\(id)", "traceId": "tr-\(id)", "status": "\(status)", "output": null, "error": null,
             "createdAt": "2026-09-28T09:10:00Z", "startedAt": null, "finishedAt": null}
            """
        }
        let trials = [
            item("r1", "var-plain", "completed"), item("r2", "var-plain", "completed"), item("r3", "var-reassuring", "completed"),
            item("r4", "var-reassuring", "completed"), item("r5", "var-terse", "running"), item("r6", "var-terse", "running"),
        ].joined(separator: ",")
        return try decode("""
        {"input": {"id": "input-run", "experimentId": "exp-tone", "input": "Explain how to roll back the failed migration and what to check afterwards.", "projectId": null, "createdAt": "2026-09-28T09:10:00Z"},
         "trials": [\(trials)]}
        """)
    }

    static func brainMemory() throws -> BrainMemoryState {
        func file(_ name: String, _ updated: String, _ content: String) -> String {
            let escaped = content.replacingOccurrences(of: "\n", with: "\\n")
            return """
            {"name": "\(name)", "path": "/home/\(name)", "exists": true, "updatedAt": "\(updated)",
             "sizeBytes": \(content.utf8.count), "lineCount": \(content.split(separator: "\n", omittingEmptySubsequences: false).count),
             "content": "\(escaped)"}
            """
        }
        let core = file("MEMORY.md", "2026-10-01T09:04:00Z", """
        # What I know about you

        ## Working style
        Prefers concise updates with clear evidence and explicit open questions.
        Writes in Vietnamese; product chrome stays in English.

        ## Defaults
        - Keep every command behind approval, with the exact command shown first.
        - Review light and dark appearances before a release.

        ## Projects
        RushDino is the main project. GraphFlow is secondary.
        """)
        let today = file("memory/daily/2026-10-01.md", "2026-10-01T08:52:00Z", """
        # 2026-10-01

        ## What happened
        - Asked for chat messages in bubbles, with agent work shown as one status bubble.
        - Approved the release checklist; the appearance review stays the last gate.

        ## Open questions
        - Which environments may the rollback touch?
        """)
        let yesterday = file("memory/daily/2026-09-30.md", "2026-09-30T12:10:00Z", """
        # 2026-09-30

        ## What happened
        - Reviewed the light and dark mockups together; nothing unreadable.
        - Prefers release notes in short bullet points.
        """)
        return try decode("""
        {"memory": \(core), "dailyFiles": [\(today), \(yesterday)], "injectedContext": [], "truncationWarnings": []}
        """)
    }

    static func brainFacts() throws -> [BrainFact] {
        func fact(_ id: String, _ subject: String, _ predicate: String, _ object: String, _ confidence: Double, _ support: Int, _ evidence: [String]) -> String {
            let snippets = "[" + evidence.map { "\"\($0)\"" }.joined(separator: ",") + "]"
            return """
            {"id": "\(id)", "subject": "\(subject)", "predicate": "\(predicate)", "object": "\(object)", "confidence": \(confidence),
             "support_count": \(support), "last_seen_at": "2026-10-01T08:52:00Z", "evidence": \(snippets)}
            """
        }
        return try decode("""
        [
          \(fact("f1", "You", "prefers", "Concise updates", 0.97, 4, ["Release checklist review · 1 Oct 2026", "MEMORY.md · Working style"])),
          \(fact("f2", "You", "writes_in", "Vietnamese", 0.95, 6, ["Every conversation since 12 Sep"])),
          \(fact("f3", "You", "works_on", "RushDino", 0.96, 9, ["Release checklist review · 1 Oct 2026"])),
          \(fact("f4", "You", "works_on", "GraphFlow", 0.84, 3, ["GraphFlow review · 29 Sep 2026"])),
          \(fact("f5", "You", "uses", "macOS 26", 0.93, 5, ["Machine status · 1 Oct 2026"])),
          \(fact("f6", "You", "uses", "Xcode", 0.91, 4, ["Release checklist review · 1 Oct 2026"])),
          \(fact("f7", "You", "requires", "Approval first", 0.94, 5, ["Rollback review · 30 Sep 2026"])),
          \(fact("f8", "You", "reviews", "Light and dark", 0.90, 3, ["2026-09-30.md · What happened"])),
          \(fact("f9", "You", "works_in", "GMT+9", 0.88, 2, ["Timestamps in your messages"])),
          \(fact("f10", "You", "dislikes", "Filler phrases", 0.74, 1, ["Release checklist review · 1 Oct 2026"])),
          \(fact("f11", "RushDino", "built_with", "Xcode", 0.82, 2, ["Machine status · 1 Oct 2026"])),
          \(fact("f12", "You", "prefers", "Dark appearance", 0.58, 1, ["One screenshot request · 28 Sep 2026"]))
        ]
        """)
    }

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
