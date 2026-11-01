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

    let creator = try experimentsStore()
    let draft = ExperimentDraft(name: "Release notes, three models", models: LabFixtures.models)
    let creatorView = NewExperimentSheet(store: creator, draft: draft)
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
        for (scene, store, details) in [("experiments", finished, false), ("experiments-details", finished, true), ("experiments-running", running, false)] {
            try snapshot(
                RootView(store: store).environment(\.colorScheme, scheme).environment(\.experimentDetailsOpen, details),
                appearance: appearance, size: details ? NSSize(width: labSize.width, height: 1240) : labSize,
                to: output.appendingPathComponent("lab-\(scene)-\(name).png")
            )
        }
        try snapshot(
            creatorView.environment(\.colorScheme, scheme), appearance: appearance, size: nil,
            to: output.appendingPathComponent("lab-new-experiment-\(name).png")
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
        "exp-notes": .init(models: 2, inputs: 2), "exp-tone": .init(models: 3, inputs: 0),
        "exp-short": .init(models: 1, inputs: 0),
    ]
    model.selectedID = "exp-notes"
    model.view = try LabFixtures.notesExperiment()
    model.results = try LabFixtures.notesResults()
    model.options = try LabFixtures.options()
    return store
}

/// Pinned Experiments records for the seeded renders.
private enum LabFixtures {
    static func experiments() throws -> [Experiment] {
        try decode("""
        [
          {"id": "exp-notes", "name": "Release notes", "description": "How two models write release notes for the same project change.", "createdAt": "2026-09-28T08:00:00Z", "archivedAt": null},
          {"id": "exp-tone", "name": "Recovery guide", "description": "Which model explains a rollback clearly when an operator is under pressure.", "createdAt": "2026-09-28T08:10:00Z", "archivedAt": null},
          {"id": "exp-short", "name": "Local model check", "description": "Does the local model keep up on everyday questions?", "createdAt": "2026-09-28T08:20:00Z", "archivedAt": null}
        ]
        """)
    }

    static let models = [
        ExperimentModel(profileId: "p1", model: "model-large"),
        ExperimentModel(profileId: "p1", model: "model-small"),
        ExperimentModel(profileId: "local", model: "local-8b"),
    ]

    static func options() throws -> Experiments.Options {
        var options = Experiments.Options()
        options.profiles = try decode("""
        [{"id": "p1", "name": "Hosted", "provider_kind": "openai", "default_model": "model-large"},
         {"id": "local", "name": "Local", "provider_kind": "ollama", "default_model": "local-8b"}]
        """)
        options.models = ["p1": ["model-large", "model-small"], "local": ["local-8b"]]
        return options
    }

    private static func view(_ id: String, _ name: String, _ description: String, models: [ExperimentModel]) throws -> ExperimentView {
        let listed = models.map { #"{"profileId": "\#($0.profileId)", "model": "\#($0.model)"}"# }.joined(separator: ",")
        return try decode("""
        {"id": "\(id)", "name": "\(name)", "description": "\(description)",
         "createdAt": "2026-09-28T08:00:00Z", "archivedAt": null, "models": [\(listed)]}
        """)
    }

    static func notesExperiment() throws -> ExperimentView {
        try view("exp-notes", "Release notes", "How two models write release notes for the same project change.", models: Array(models.prefix(2)))
    }

    static func toneExperiment() throws -> ExperimentView {
        try view("exp-tone", "Recovery guide", "Which model explains a rollback clearly when an operator is under pressure.", models: models)
    }

    static func emptyResults(id: String) throws -> ExperimentResults {
        try decode(#"{"experimentId": "\#(id)", "models": [], "inputs": []}"#)
    }

    private static func trial(
        _ id: String, input: String, model: String, index: Int, status: String = "completed", output: String? = nil,
        error: String? = nil, cost: Int, diff: String = "null", cli: String = #"{"calls": [], "missed": []}"#
    ) -> String {
        """
        {"id": "\(id)", "experimentId": "exp-notes", "inputId": "\(input)", "profileId": "p1", "model": "\(model)",
         "epochId": "epoch-14", "repeatIndex": \(index),
         "conversationId": "c-\(id)", "traceId": "tr-\(id)", "status": "\(status)",
         "output": \(output.map { "\"\($0)\"" } ?? "null"), "error": \(error.map { "\"\($0)\"" } ?? "null"),
         "cli": \(cli),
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

    private static let specCli = """
    {"calls": [{"command": "rushdino project spec get --project rushdino release --json", "argv": [], "fixture": 0, "exitCode": 0},
               {"command": "rushdino library search migration --json", "argv": [], "fixture": null, "exitCode": 1}],
     "missed": []}
    """

    private static func modelResults(_ model: String, trials: [String]) -> String {
        """
        {"profileId": "p1", "model": "\(model)", "statusCounts": {}, "spread": {}, "trials": [\(trials.joined(separator: ","))]}
        """
    }

    private static func summary(_ model: String, trials: Int, cost: Int) -> String {
        """
        {"profileId": "p1", "model": "\(model)", "trials": \(trials),
         "figures": {"calls": \(3 * trials), "turns": \(trials), "toolCalls": \(4 * trials), "failures": 0,
                     "tokens": {"prompt": \(18200 * trials), "completion": \(740 * trials), "cacheRead": \(10800 * trials), "cacheWrite": 0},
                     "costMicroUsd": \(cost),
                     "tokensPerTurn": {"prompt": 18200, "completion": 740, "cacheRead": 10800, "cacheWrite": 0},
                     "cacheHitRate": 0.59, "costPerTurnMicroUsd": \(cost / trials), "latencyP50Ms": 4400, "latencyP95Ms": 4800,
                     "llmIterationsPerTurn": 3, "toolCallsPerTurn": 4, "failureRate": 0,
                     "failureRateByClass": {}, "meanPromptBreakdown": {}, "sampleTraceIds": []}}
        """
    }

    static func notesResults() throws -> ExperimentResults {
        let first = """
        {"input": {"id": "input-1", "experimentId": "exp-notes", "input": "Rewrite the 0.9.2 release notes so an operator knows what changed and what to check first.", "projectId": null, "createdAt": "2026-09-27T08:20:00Z"},
         "models": [
           \(modelResults("model-large", trials: [
               trial("t1a", input: "input-1", model: "model-large", index: 0, output: "Start with the migration: 0042 adds the recovery journal, so confirm your backup before upgrading.", cost: 29100, diff: releaseDiff),
           ])),
           \(modelResults("model-small", trials: [
               trial("t1b", input: "input-1", model: "model-small", index: 0, output: "Release 0.9.2 makes recovery safer: operators can now roll back a failed migration without losing data.", cost: 29700),
           ]))
         ]}
        """
        let second = """
        {"input": {"id": "input-2", "experimentId": "exp-notes", "input": "Write the operator-facing release summary for the new migration recovery flow.", "projectId": "rushdino", "createdAt": "2026-09-28T08:48:00Z"},
         "models": [
           \(modelResults("model-large", trials: [
               trial("t2a", input: "input-2", model: "model-large", index: 0, output: "RushDino now verifies database recovery notes before release. Operators can inspect the migration path, confirm the backup, and resume safely after a restart.", cost: 28600),
               trial("t2c", input: "input-2", model: "model-large", index: 1, output: "Before each release RushDino checks the database recovery notes. Operators can inspect the migration path, confirm the backup and resume safely after a restart.", cost: 28100),
           ])),
           \(modelResults("model-small", trials: [
               trial("t2b", input: "input-2", model: "model-small", index: 0, output: "Operators can recover safely after a restart. RushDino checks the database migration path and backup before the release proceeds.", cost: 29100, diff: releaseDiff, cli: specCli),
               trial("t2d", input: "input-2", model: "model-small", index: 1, status: "failed", error: "Stopped: the command timed out after 10 s.", cost: 11200),
           ]))
         ]}
        """
        return try decode("""
        {"experimentId": "exp-notes",
         "models": [\(summary("model-large", trials: 3, cost: 85800)), \(summary("model-small", trials: 3, cost: 70000))],
         "inputs": [\(first), \(second)]}
        """)
    }

    static func running() throws -> TrialsResponse {
        func item(_ id: String, _ model: ExperimentModel, _ status: String) -> String {
            """
            {"id": "\(id)", "experimentId": "exp-tone", "inputId": "input-run", "profileId": "\(model.profileId)",
             "model": "\(model.model)", "epochId": "epoch-14", "repeatIndex": 0,
             "conversationId": "c-\(id)", "traceId": "tr-\(id)", "status": "\(status)", "output": null, "error": null,
             "cli": null, "createdAt": "2026-09-28T09:10:00Z", "startedAt": null, "finishedAt": null}
            """
        }
        let trials = [
            item("r1", models[0], "completed"), item("r2", models[0], "completed"), item("r3", models[1], "completed"),
            item("r4", models[1], "completed"), item("r5", models[2], "running"), item("r6", models[2], "running"),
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
        - Keep every command confined and recorded in the trace.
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
          \(fact("f7", "You", "prefers", "Short answers first", 0.94, 5, ["Rollback review · 30 Sep 2026"])),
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
