import Foundation
import RushDinoCore

/// A Project with plans, runs, Specs, caps, pins and uploads for the page screenshots.
@MainActor
enum ProjectFixtures {
    static let projectID = "project-rushdino"

    static func store() throws -> AppStore {
        let store = AppStore()
        store.launching = false
        store.booted = true
        store.killSwitch = KillSwitchState(engaged: false, changedBy: nil, changedAt: nil)
        store.conversations = try SeedFixtures.conversations()
        let detail = try detail()
        store.projects = [detail.project]
        store.projectDetail = detail
        store.projectPlans = detail.plans
        store.selectedProjectID = projectID
        store.selection = .project(projectID)
        store.projectSpecs[projectID] = try specs()
        store.projectPins[projectID] = try decode(
            #"{"items": ["library/glossary.md", "specs/macos-workspace.md"], "estimatedTokens": 1840, "capTokens": 12000}"#
        )
        store.projectUploads[projectID] = try uploads()
        store.limitsToday = try limits()
        store.agentChatVisible = false
        return store
    }

    static func detail() throws -> ProjectDetail {
        let project: ProjectSummary = try decode("""
        {"id": "\(projectID)", "name": "RushDino",
         "description": "A local-first AI workspace with approval gates, traceable agent work, and a native macOS operator surface.",
         "path": "\(NSHomeDirectory())/Code/RushDino", "planCount": 6,
         "folders": [
           {"id": "f1", "projectId": "\(projectID)", "path": "\(NSHomeDirectory())/Code/RushDino/macos", "name": "macOS app", "createdAt": "2026-09-20T09:00:00Z"},
           {"id": "f2", "projectId": "\(projectID)", "path": "\(NSHomeDirectory())/Code/RushDino/docs", "name": "Documentation", "createdAt": "2026-09-20T09:01:00Z"}
         ],
         "createdAt": "2026-09-20T09:00:00Z", "updatedAt": "2026-10-01T09:00:00Z",
         "dailyUsdCap": 10, "dailyTokensCap": 250000, "pmAgentId": "pm-rushdino", "pmState": "ready"}
        """)
        let plans: [PlanSummary] = try decode("""
        [
          {"planId": "p1", "objective": "Prepare the release checklist and macOS appearance review", "state": "running",
           "planVersion": 3, "createdAt": "\(ago(hours: 3))", "updatedAt": "\(ago(minutes: 12))"},
          {"planId": "p2", "objective": "Verify the database migration rollback notes", "state": "waiting_for_input",
           "planVersion": 2, "createdAt": "\(ago(hours: 20))", "updatedAt": "\(ago(minutes: 34))"},
          {"planId": "p3", "objective": "Audit setup and recovery documentation", "state": "completed",
           "planVersion": 2, "createdAt": "\(ago(hours: 30))", "updatedAt": "\(ago(hours: 26))"},
          {"planId": "p4", "objective": "Draft the 0.9.1 changelog", "state": "completed",
           "planVersion": 1, "createdAt": "\(ago(hours: 80))", "updatedAt": "\(ago(hours: 76))"},
          {"planId": "p5", "objective": "Reindex the Library after folder changes", "state": "failed",
           "reason": "Provider returned 429 · retries exhausted", "planVersion": 1,
           "createdAt": "\(ago(hours: 100))", "updatedAt": "\(ago(hours: 98))"},
          {"planId": "p6", "objective": "Plan the beta onboarding flow", "state": "draft",
           "planVersion": 1, "createdAt": "\(ago(hours: 120))", "updatedAt": "\(ago(hours: 120))"}
        ]
        """)
        let activity: [ProjectActivity] = try decode("""
        [
          {"id": "r1", "conversationId": "c1", "kind": "assistant", "state": "failed", "title": "Verify rollback notes",
           "createdAt": "\(ago(minutes: 90))", "completedAt": "\(ago(minutes: 90, plus: 12.8))", "taskId": "t1", "traceId": "tr1",
           "executions": {"total": 1, "running": 0, "failed": 1, "unknown": 0, "cleanupUnconfirmed": 0}},
          {"id": "r2", "conversationId": "c2", "kind": "assistant", "state": "running", "title": "Prepare the release checklist and macOS appearance review",
           "createdAt": "\(ago(minutes: 12))", "taskId": "t2",
           "executions": {"total": 4, "running": 2, "failed": 0, "unknown": 0, "cleanupUnconfirmed": 0}},
          {"id": "r3", "conversationId": "c2", "kind": "assistant", "state": "completed", "title": "Keep the chat and Decisions panel clear",
           "createdAt": "\(ago(minutes: 40))", "completedAt": "\(ago(minutes: 40, plus: 1.4))", "traceId": "tr3"},
          {"id": "r4", "conversationId": "c2", "kind": "assistant", "state": "completed", "title": "Compare release checklist",
           "createdAt": "\(ago(minutes: 60))", "completedAt": "\(ago(minutes: 60, plus: 4.2))", "traceId": "tr4"},
          {"id": "r5", "conversationId": "c3", "kind": "assistant", "state": "completed", "title": "Audit setup and recovery documentation",
           "createdAt": "\(ago(hours: 30))", "completedAt": "\(ago(hours: 30, plus: 156))", "taskId": "t5",
           "executions": {"total": 3, "running": 0, "failed": 0, "unknown": 0, "cleanupUnconfirmed": 0}},
          {"id": "r6", "conversationId": "c1", "kind": "assistant", "state": "awaiting_input", "title": "Verify the database migration rollback notes",
           "createdAt": "\(ago(hours: 28))", "taskId": "t6",
           "executions": {"total": 2, "running": 0, "failed": 0, "unknown": 1, "cleanupUnconfirmed": 0}},
          {"id": "r7", "conversationId": "c3", "kind": "assistant", "state": "failed", "title": "Reindex the Library after folder changes",
           "createdAt": "\(ago(hours: 100))", "completedAt": "\(ago(hours: 100, plus: 41))", "taskId": "t7",
           "executions": {"total": 5, "running": 0, "failed": 2, "unknown": 0, "cleanupUnconfirmed": 0}}
        ]
        """)
        let conversations: [ConversationSummary] = try decode("""
        [
          {"id": "c1", "title": "Rollback review", "source": "desktop", "kind": "chat", "projectId": "\(projectID)"},
          {"id": "c2", "title": "Release checklist review", "source": "desktop", "kind": "chat", "projectId": "\(projectID)"},
          {"id": "c3", "title": "Documentation audit", "source": "desktop", "kind": "chat", "projectId": "\(projectID)"}
        ]
        """)
        return ProjectDetail(project: project, plans: plans, conversations: conversations, activity: activity)
    }

    static func specs() throws -> [SpecSummary] {
        try decode("""
        [
          {"slug": "release-readiness", "title": "Release readiness", "current": 4, "openState": "submitted",
           "path": "specs/release-readiness.md", "drift": 1},
          {"slug": "macos-workspace", "title": "macOS workspace", "current": 3, "path": "specs/macos-workspace.md", "drift": 0},
          {"slug": "recovery-guide", "title": "Database recovery guide", "current": 2, "path": "specs/recovery-guide.md", "drift": 0}
        ]
        """)
    }

    static func uploads() throws -> [LibraryUpload] {
        try decode("""
        [
          {"name": "Release candidate 0.9.2.pdf", "path": "uploads/release-candidate.pdf", "textPath": "uploads/release-candidate.txt",
           "bytes": 412000, "textBytes": 9200, "uploadedAt": "\(ago(hours: 5))"},
          {"name": "Operator guide.docx", "path": "uploads/operator-guide.docx", "textPath": "uploads/operator-guide.txt",
           "bytes": 88000, "textBytes": 14100, "uploadedAt": "\(ago(hours: 52))"}
        ]
        """)
    }

    static func limits() throws -> LimitsToday {
        try decode("""
        {"day": "2026-10-03", "spentUsd": 2.45, "heldUsd": 0, "usedUsd": 2.45,
         "caps": [{"scope": "project", "projectId": "\(projectID)", "projectName": "RushDino",
                   "usedUsd": 2.45, "capUsd": 10, "usedTokens": 41000, "capTokens": 250000}]}
        """)
    }

    private static func ago(minutes: Double = 0, hours: Double = 0, plus seconds: Double = 0) -> String {
        let date = Date().addingTimeInterval(-(minutes * 60 + hours * 3600) + seconds)
        return ISO8601DateFormatter().string(from: date)
    }

    private static func decode<T: Decodable>(_ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }
}
