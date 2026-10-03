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
           "content": "Fix the flaky retry test in the orchestration crate."},
          {"id": "a1", "role": "assistant", "created_at": "2026-09-28T09:10:04Z", "content": "",
           "tool_calls": [{"id": "call-1", "name": "grep",
                           "arguments": {"pattern": "retry_backoff", "path": "crates/server/src/orchestration"}}]},
          {"id": "call-1", "role": "tool", "created_at": "2026-09-28T09:10:05Z",
           "content": "retry.rs:42: tokio::time::sleep(retry_backoff(attempt)).await;"},
          {"id": "a2", "role": "assistant", "created_at": "2026-09-28T09:11:40Z",
           "content": "The test waited on the real clock. It now runs on Tokio's paused clock, so the backoff advances deterministically. It passed 200 runs in a row."},
          {"id": "u2", "role": "user", "created_at": "2026-09-28T09:14:00Z",
           "content": "Nice. Run the whole workspace suite before you open the PR."},
          {"id": "a3", "role": "assistant", "created_at": "2026-09-28T09:14:03Z",
           "content": "Running `cargo test --workspace` next. Launching the process needs your approval."}
        ]
        """)
    }

    static func unansweredUserMessage() throws -> ChatMessage {
        try decode("""
        {"id": "u3", "role": "user", "created_at": "2026-09-28T09:20:00Z", "traceId": "trace-failed",
         "content": "Then open the PR against dev."}
        """)
    }

    static func commandApproval() throws -> CommandApproval {
        try decode("""
        {"approvalId": "appr-tests", "kind": "command", "state": "pending", "version": 1,
         "taskId": "task-tests", "projectId": "rushdino", "conversationId": "\(conversationID)",
         "commandId": "exec.process", "effects": ["process_execution"],
         "resources": [{"resource": "workspace", "workspaceId": "rushdino", "path": "~/Code/RushDino"}],
         "arguments": {"argv": ["cargo", "test", "--workspace"]}, "capabilitiesDelta": [],
         "reason": "Run the workspace tests before opening the PR.",
         "expiresAt": "2026-09-28T12:30:00Z"}
        """)
    }

    static func toolApproval() throws -> ApprovalQueueItem {
        try decode("""
        {"requestId": "req-notes", "sessionId": "session-desktop", "conversationId": "\(conversationID)",
         "tool": "write", "args": {"path": "docs/release-notes.md"}}
        """)
    }

    static let runningPlanID = "plan-release-notes"

    static func plans() throws -> [PlanSummary] {
        try decode("""
        [
          {"planId": "\(runningPlanID)", "objective": "Publish the 0.9 release notes", "state": "running",
           "planVersion": 2, "revisionId": "rev-2", "conversationId": "\(conversationID)",
           "createdAt": "2026-09-28T08:40:00Z", "updatedAt": "2026-09-28T09:32:00Z"},
          {"planId": "plan-deps", "objective": "Update the Rust toolchain and dependencies", "state": "completed",
           "planVersion": 1, "revisionId": "rev-1", "conversationId": "\(conversationID)", "createdAt": "2026-09-27T16:02:00Z", "updatedAt": "2026-09-27T17:20:00Z"},
          {"planId": "plan-bench", "objective": "Benchmark the knowledge graph import", "state": "failed",
           "reason": "The benchmark host ran out of disk space.", "planVersion": 1, "revisionId": "rev-1",
           "conversationId": "\(conversationID)",
           "createdAt": "2026-09-27T11:15:00Z", "updatedAt": "2026-09-27T11:48:00Z"}
        ]
        """)
    }

    static func planDetail() throws -> PlanDetail {
        try decode("""
        {"planId": "\(runningPlanID)", "objective": "Publish the 0.9 release notes", "state": "running",
         "planVersion": 2, "revisionId": "rev-2", "conversationId": "\(conversationID)",
         "createdAt": "2026-09-28T08:40:00Z", "updatedAt": "2026-09-28T09:32:00Z",
         "graph": {"schemaVersion": 1, "objective": "Publish the 0.9 release notes",
           "criteria": ["Every merged PR since 0.8 is listed", "The page builds without warnings"],
           "maxConcurrency": 2,
           "nodes": [
             {"id": "collect", "instructions": "List every PR merged into dev since the 0.8 tag.", "capability": "agent",
              "dependsOn": [], "inputs": [], "outputs": ["prs"], "timeoutSeconds": 600, "maxAttempts": 2},
             {"id": "group", "instructions": "Group the PRs into features, fixes and internal changes.", "capability": "agent",
              "dependsOn": ["collect"], "inputs": ["prs"], "outputs": ["groups"], "timeoutSeconds": 600, "maxAttempts": 2},
             {"id": "draft", "instructions": "Draft the release notes in the house style.", "capability": "agent",
              "dependsOn": ["group"], "inputs": ["groups"], "outputs": ["notes"], "timeoutSeconds": 900, "maxAttempts": 2},
             {"id": "review", "instructions": "Check every entry against its PR and fix wrong claims.", "capability": "agent",
              "dependsOn": ["draft"], "inputs": ["notes"], "outputs": ["reviewed"], "timeoutSeconds": 900, "maxAttempts": 2},
             {"id": "publish", "instructions": "Add the page to the landing site and build it.", "capability": "agent",
              "dependsOn": ["review"], "inputs": ["reviewed"], "outputs": [], "timeoutSeconds": 600, "maxAttempts": 1}
           ]},
         "attempts": [
           {"attemptId": "att-collect", "revisionId": "rev-2", "nodeId": "collect", "ordinal": 1, "status": "completed",
            "output": "38 PRs merged since v0.8.0.", "startedAt": "2026-09-28T08:41:00Z", "completedAt": "2026-09-28T08:44:10Z"},
           {"attemptId": "att-group", "revisionId": "rev-2", "nodeId": "group", "ordinal": 1, "status": "completed",
            "output": "12 features, 19 fixes, 7 internal.", "startedAt": "2026-09-28T08:44:12Z", "completedAt": "2026-09-28T08:49:30Z"},
           {"attemptId": "att-draft", "revisionId": "rev-2", "nodeId": "draft", "ordinal": 1, "status": "running",
            "startedAt": "2026-09-28T08:49:32Z"}
         ],
         "availableActions": ["pause", "cancel"]}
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
