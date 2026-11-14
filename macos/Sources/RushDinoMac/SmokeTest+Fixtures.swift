import Foundation
import RushDinoCore

/// Pinned records for the seeded page renders.
enum SeedFixtures {
    static let conversationID = ConversationSelection.desktopDefaultID
    static let composerText = "Then open the PR against dev."

    static func conversations() throws -> [ConversationSummary] {
        try decode("""
        [{"id": "\(conversationID)", "title": "Release prep", "source": "desktop", "kind": "chat",
          "createdAt": "2026-09-28T08:30:00Z", "updatedAt": "2026-09-28T09:14:03Z"}]
        """)
    }

    static func messages() throws -> [ChatMessage] {
        try decode("""
        [
          {"id": "u1", "role": "user", "created_at": "2026-09-28T09:10:00Z",
           "content": "Fix the flaky retry test in the scheduler crate."},
          {"id": "a1", "role": "assistant", "created_at": "2026-09-28T09:10:04Z", "content": "",
           "tool_calls": [{"id": "call-1", "name": "grep",
                           "arguments": {"pattern": "retry_backoff", "path": "crates/server/src/scheduler"}}]},
          {"id": "call-1", "role": "tool", "created_at": "2026-09-28T09:10:05Z",
           "content": "retry.rs:42: tokio::time::sleep(retry_backoff(attempt)).await;"},
          {"id": "a2", "role": "assistant", "created_at": "2026-09-28T09:11:40Z",
           "content": "The test waited on the real clock. It now runs on Tokio's paused clock, so the backoff advances deterministically. It passed 200 runs in a row."},
          {"id": "u2", "role": "user", "created_at": "2026-09-28T09:14:00Z",
           "content": "Nice. Run the whole workspace suite before you open the PR."},
          {"id": "a3", "role": "assistant", "created_at": "2026-09-28T09:14:03Z",
           "content": "Running `cargo test --workspace` next. It takes about a minute."}
        ]
        """)
    }

    static func unansweredUserMessage() throws -> ChatMessage {
        try decode("""
        {"id": "u3", "role": "user", "created_at": "2026-09-28T09:20:00Z", "traceId": "trace-failed",
         "content": "Then open the PR against dev."}
        """)
    }

    static let editedAgentID = "rex"

    static func agents() throws -> [AgentSummary] {
        try decode("""
        [
          {"id": "\(editedAgentID)", "name": "Rex", "emoji": "🦖", "workspace": "", "tools": "read, grep, bash",
           "description": "Reviews pull requests and runs the test suite before merge.",
           "inboxEnabled": true, "dataCapable": false},
          {"id": "milo", "name": "Milo", "emoji": "🦕", "workspace": "", "tools": "web_search, web_fetch",
           "description": "Researches libraries and writes short comparisons.",
           "inboxEnabled": true, "dataCapable": false, "claimTags": "research"},
          {"id": "pip", "name": "Pip", "emoji": "🦖", "workspace": "", "tools": "read, write",
           "description": "Keeps the changelog and release notes up to date.",
           "inboxEnabled": false, "dataCapable": false,
           "consecutiveFailures": 3, "failingRunIds": ["run-1", "run-2", "run-3"],
           "pausedReason": "\(PauseReason.autoPausedFailures)", "pausedAt": "2026-09-28T07:55:00Z"}
        ]
        """)
    }

    static func agentRuntime() throws -> AgentRuntime {
        try decode("""
        {"toolsProfile": "custom", "toolSections": [],
         "files": [{"name": "\(editedAgentID).md", "path": "agents/\(editedAgentID).md", "size": "1 KB",
                    "updatedAt": "2026-09-27T10:00:00Z", "missing": false,
                    "content": "---\\nname: Rex\\n---\\nReview each pull request for correctness first, style second.\\n\\nRun the full test suite before approving. Report failures with the exact command and output."}],
         "skills": [
           {"name": "code-review", "description": "Review a diff for bugs and risky changes", "group": "engineering", "source": "bundled", "enabled": true},
           {"name": "rust-testing", "description": "Write and run Rust tests", "group": "engineering", "source": "bundled", "enabled": true},
           {"name": "release-checklist", "description": "Walk the release checklist", "group": "engineering", "source": "bundled", "enabled": true}
         ]}
        """)
    }

    static let availableSkills = [
        AvailableSkill(name: "code-review", description: "Review a diff for bugs and risky changes"),
        AvailableSkill(name: "rust-testing", description: "Write and run Rust tests"),
        AvailableSkill(name: "release-checklist", description: "Walk the release checklist"),
        AvailableSkill(name: "brand-voice", description: "Write in the RushDino voice"),
        AvailableSkill(name: "sql-migrations", description: "Plan and write SQLite migrations"),
        AvailableSkill(name: "swiftui-layout", description: "Lay out native macOS views"),
    ]

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
