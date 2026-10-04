import AppKit
import RushDinoCore
import SwiftUI

/// The agent's question in the chat and the dock, the Dino settings panel and its file sheet, and the
/// Skills page in both views, dark and light, to `RUSHDINO_PAGES_ARTIFACT_DIR`.
@MainActor
func renderDinoScenes(_ output: URL) throws {
    let suite = "dino-scenes-smoke-\(UUID().uuidString)"
    guard let grid = UserDefaults(suiteName: suite + "-grid"), let list = UserDefaults(suiteName: suite + "-list") else {
        throw APIError(message: "dino scenes: could not isolate view preferences")
    }
    defer {
        grid.removePersistentDomain(forName: suite + "-grid")
        list.removePersistentDomain(forName: suite + "-list")
    }
    grid.set(HerdViewMode.grid.rawValue, forKey: "skillsViewMode")
    list.set(HerdViewMode.list.rawValue, forKey: "skillsViewMode")

    func dinoStore(_ store: AppStore) throws -> AppStore {
        store.dinoFiles = try DinoFixtures.files()
        store.skills = DinoFixtures.skills
        store.skillsLoaded = true
        store.registeredTools = RegisteredToolItem.fallbackTools
        store.limitsToday = try WorkspaceFixtures.limits(spent: 4.28)
        return store
    }

    let asking = try dinoStore(seededChat())
    asking.pendingInputRequests = [try DinoFixtures.question()]
    asking.composerText = ""

    let answered = try dinoStore(seededChat())
    answered.answeredQuestions = [AnsweredQuestion(
        id: "req-gate", title: "Which check should I run first?", answer: "Recovery steps", skipped: false,
        conversationId: SeedFixtures.conversationID, afterMessageID: "a3"
    )]

    let skipped = try dinoStore(seededChat())
    skipped.answeredQuestions = [AnsweredQuestion(
        id: "req-skip", title: "Which check should I run first?", answer: nil, skipped: true,
        conversationId: SeedFixtures.conversationID, afterMessageID: "a3"
    )]

    let form = try dinoStore(seededChat())
    form.pendingInputRequests = [try DinoFixtures.form()]

    let dock = try dinoStore(seededStore())
    dock.selection = .workspace(.automations)
    dock.messages = try SeedFixtures.messages()
    dock.agentChatVisible = true
    dock.pendingInputRequests = [try DinoFixtures.question()]

    let sheet = try dinoStore(seededStore())

    func skills() throws -> AppStore {
        let store = try dinoStore(seededStore())
        store.selection = .workspace(.skills)
        store.agentChatVisible = false
        return store
    }

    let scenes: [(String, PageScheme, AnyView, NSSize)] = [
        ("chat-question", .light, AnyView(RootView(store: asking)), pageSize),
        ("chat-question", .dark, AnyView(RootView(store: asking)), pageSize),
        ("chat-question-answered", .dark, AnyView(RootView(store: answered)), pageSize),
        ("chat-question-skipped", .light, AnyView(RootView(store: skipped)), pageSize),
        ("chat-input-form", .light, AnyView(RootView(store: form)), pageSize),
        ("dock-question", .light, AnyView(RootView(store: dock)), pageSize),
        ("dino-file-sheet", .light, AnyView(DinoFileSheet(store: sheet, kind: .soul).controlKit()), NSSize(width: 600, height: 520)),
        ("dino-file-sheet", .dark, AnyView(DinoFileSheet(store: sheet, kind: .instructions).controlKit()), NSSize(width: 600, height: 520)),
        ("skills-list", .light, AnyView(RootView(store: try skills()).defaultAppStorage(list)), pageSize),
        ("skills-list", .dark, AnyView(RootView(store: try skills()).defaultAppStorage(list)), pageSize),
        ("skills-grid", .light, AnyView(RootView(store: try skills()).defaultAppStorage(grid)), pageSize),
        ("skills-grid-open", .dark, AnyView(
            RootView(store: try skills()).defaultAppStorage(grid).environment(\.skillsPreviewSelection, "code-review")
        ), pageSize),
        ("skills-yours", .light, AnyView(
            RootView(store: try skills()).defaultAppStorage(list).environment(\.skillsPreviewSelection, "release-checklist")
        ), pageSize),
    ]
    for (name, scheme, view, size) in scenes {
        try snapshot(
            view.environment(\.colorScheme, scheme.colorScheme), appearance: scheme.appearance, size: size,
            to: output.appendingPathComponent("scene-\(name)-\(scheme.name).png")
        )
    }

    let empty = try seededStore()
    empty.selection = .workspace(.skills)
    empty.skillsLoaded = true
    try snapshot(
        RootView(store: empty).defaultAppStorage(list).environment(\.colorScheme, .light), appearance: .aqua, size: pageSize,
        to: output.appendingPathComponent("scene-skills-empty-light.png")
    )
}

private let pageSize = NSSize(width: 1180, height: 720)

private struct PageScheme {
    let name: String
    let colorScheme: ColorScheme
    let appearance: NSAppearance.Name

    static let light = PageScheme(name: "light", colorScheme: .light, appearance: .aqua)
    static let dark = PageScheme(name: "dark", colorScheme: .dark, appearance: .darkAqua)
}

private enum DinoFixtures {
    static func question() throws -> InputRequest {
        try decode("""
        {"request_id": "req-gate", "conversation_id": "\(SeedFixtures.conversationID)",
         "payload": {"spec": {"title": "Which check should I run first?",
           "fields": [{"name": "check", "label": "Check", "type": "select", "required": true,
             "options": [{"label": "Appearance review", "value": "appearance"},
                         {"label": "Recovery steps", "value": "recovery"},
                         {"label": "Migration note", "value": "migration"}]}]}}}
        """)
    }

    static func form() throws -> InputRequest {
        try decode("""
        {"request_id": "req-form", "conversation_id": "\(SeedFixtures.conversationID)",
         "payload": {"spec": {"title": "Name the release branch", "description": "The branch the notes are written on.",
           "fields": [{"name": "branch", "label": "Branch", "type": "text", "required": true, "placeholder": "release/0.9"},
                      {"name": "draft", "label": "Open as a draft PR", "type": "boolean"}]}}}
        """)
    }

    static func files() throws -> [DinoFile] {
        func file(_ name: String, _ content: String) throws -> BrainMemoryFile {
            let body = try JSONEncoder().encode(content)
            let lines = content.split(separator: "\n").count
            return try decode("""
            {"name": "\(name)", "path": "/tmp/rushdino/\(name)", "exists": true, "updatedAt": null,
             "sizeBytes": \(content.utf8.count), "lineCount": \(lines),
             "content": \(String(decoding: body, as: UTF8.self))}
            """)
        }
        return [
            DinoFile(kind: .soul, file: try file("SOUL.md", """
            # Soul

            I am calm, direct and brief.
            I do the work before I ask, and I ask only when a wrong guess would cost you time.
            I say what I did, what I did not do, and what is left.
            I keep my promises small and my reports honest.
            """)),
            DinoFile(kind: .identity, file: try file("IDENTITY.md", """
            # Identity

            Name: Dino
            Role: the main assistant of RushDino. I talk with you and I lead the team of agents that does the work.
            Voice: plain and warm, no filler.
            """)),
            DinoFile(kind: .instructions, file: try file("AGENTS.md", """
            # Instructions

            - Split a request into steps and give each step to the teammate best suited to it.
            - Check every result against the goal before reporting it.
            - Ask the user only through ask_user_question, and only when the answer changes the work.
            - Never put a secret in a chat message.
            """)),
            DinoFile(kind: .user, file: try file("USER.md", """
            # About Kien

            - Prefers concise replies.
            - Writes in Vietnamese.
            - Works in ~/Code/RushDino.
            """)),
        ]
    }

    static let skills: [SkillRecord] = [
        SkillRecord(
            name: "release-checklist", description: "Walk the 0.9 release gates and report what is still open.",
            instructions: "# Release checklist\n\n1. Read docs/release-checklist.md.\n2. Check each gate against the branch.\n3. Report open gates with owners.",
            path: "~/.rushdino/skills/release-checklist/SKILL.md", tools: ["read", "grep"]
        ),
        SkillRecord(
            name: "brand-voice", description: "Write copy in the RushDino voice: plain, warm, no filler.",
            instructions: "# Brand voice\n\nShort sentences. Say what happened. No exclamation marks.",
            path: "~/.rushdino/skills/brand-voice/SKILL.md"
        ),
        SkillRecord(
            name: "code-review",
            description: "Review changes since a fixed point on two separate axes, Standards and Spec.",
            instructions: "# Code review\n\nReview the diff on two axes.\n\n## Standards\nDoes the change follow the repository's conventions?\n\n## Spec\nDoes the change do what the Spec says, and only that?",
            path: "~/.rushdino/skills/code-review/SKILL.md", tools: ["bash", "read", "glob", "grep", "spec", "delegate"], isBuiltIn: true,
            usedBy: [SkillUser(id: "systems-reviewer", name: "Systems Reviewer"), SkillUser(id: "quality-keeper", name: "Quality Keeper")],
            evals: SkillEvals(suiteId: "suite-1", inputs: 4, lastRun: SkillEvalRun(runId: "srun-1", experimentId: "exp-1", status: "passed", at: "2026-10-03T09:12:00Z"))
        ),
        SkillRecord(
            name: "diagnosing-bugs", description: "Find the cause of a failing test or a wrong result before changing code.",
            instructions: "# Diagnosing bugs\n\nReproduce first. Then narrow. Then fix.",
            path: "~/.rushdino/skills/diagnosing-bugs/SKILL.md", tools: ["bash", "read", "grep"], isBuiltIn: true,
            evals: SkillEvals(suiteId: "suite-2", inputs: 2, lastRun: SkillEvalRun(runId: "srun-2", experimentId: "exp-2", status: "failed", at: "2026-10-02T15:40:00Z"))
        ),
        SkillRecord(
            name: "handoff", description: "Write a handoff note so another agent can continue the work.",
            instructions: "# Handoff\n\nState the goal, what is done, what is left and where the files are.",
            path: "~/.rushdino/skills/handoff/SKILL.md", isBuiltIn: true
        ),
        SkillRecord(
            name: "implement", description: "Build a change from a Spec in small verified steps.",
            instructions: "# Implement\n\nWork from the Spec. Run the checks after each step.",
            path: "~/.rushdino/skills/implement/SKILL.md", tools: ["bash", "read", "write", "edit"], isBuiltIn: true
        ),
        SkillRecord(
            name: "writing", description: "Draft and edit prose for clarity.",
            instructions: "# Writing\n\nLead with the point. Cut what does not carry weight.",
            path: "~/.rushdino/skills/writing/SKILL.md", isBuiltIn: true
        ),
    ]

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
