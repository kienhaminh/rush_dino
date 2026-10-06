import RushDinoCore
import SwiftUI

/// Overview tab: workflow counts, running workflows and Specs on the left; caps and folders on the right.
@MainActor
struct ProjectOverviewTab: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    let workflows: [WorkflowSummary]
    let select: (ProjectTab) -> Void
    let unlink: (WorkflowSummary) -> Void

    @State private var wide = true

    private func count(_ bucket: WorkflowBucket) -> Int {
        workflows.filter { WorkflowBucket(state: $0.state) == bucket }.count
    }

    /// Workflows that are running or waiting; the latest ones when none are.
    private var shown: [WorkflowSummary] {
        let active = workflows.filter { WorkflowBucket(state: $0.state) == .running }
        return active.isEmpty ? Array(workflows.prefix(3)) : active
    }

    var body: some View {
        ScrollView {
            Group {
                if wide {
                    HStack(alignment: .top, spacing: 36) {
                        left.frame(maxWidth: .infinity, alignment: .leading)
                        rail.frame(width: 288)
                    }
                } else {
                    VStack(alignment: .leading, spacing: 28) {
                        left
                        rail
                    }
                }
            }
            .padding(.horizontal, 24)
            .padding(.top, 16)
            .padding(.bottom, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
            .onGeometryChange(for: Bool.self) { $0.size.width >= 820 } action: { wide = $0 }
        }
    }

    private var left: some View {
        VStack(alignment: .leading, spacing: 0) {
            stats
            VStack(alignment: .leading, spacing: 6) {
                PageSectionHeader("Workflows", count: workflows.count) {
                    Button("View all") { select(.workflows) }.buttonStyle(.ghost).controlSize(.small)
                }
                if workflows.isEmpty {
                    Text("No workflows yet. Link an existing workflow, or start a chat and ask the assistant to plan work for \(project.name).")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .padding(.vertical, 6)
                }
                ForEach(shown) { workflow in
                    WorkflowSummaryRow(workflow: workflow, store: store, unlink: unlink)
                }
            }
            .padding(.top, 26)
            VStack(alignment: .leading, spacing: 6) {
                PageSectionHeader("Specs", count: store.projectSpecs[project.id].map(\.count)) {
                    Button("Open in Library") { select(.library) }.controlSize(.small)
                }
                ProjectSpecsList(store: store, projectID: project.id)
            }
            .padding(.top, 28)
            ProjectLearningSection(store: store, projectID: project.id)
                .padding(.top, 28)
        }
    }

    private var rail: some View {
        VStack(alignment: .leading, spacing: 26) {
            ProjectCapsSection(store: store, project: project)
            ProjectFoldersSection(store: store, project: project)
        }
    }

    private var stats: some View {
        HStack(alignment: .top, spacing: 56) {
            stat("Workflows", workflows.count)
            stat("Running", count(.running), tint: Tone.live.text)
            stat("Completed", count(.completed))
            stat("Failed", count(.failed))
        }
        .padding(.top, 2)
    }

    private func stat(_ label: String, _ value: Int, tint: Color = Theme.text) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label).font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
            Text("\(value)")
                .font(.system(size: 22, weight: .semibold))
                .tracking(-0.4)
                .monospacedDigit()
                .foregroundStyle(value == 0 ? Theme.text : tint)
        }
        .accessibilityElement(children: .combine)
    }
}

/// A workflow as one overview row: status dot, objective, what it is waiting on, and a status pill.
private struct WorkflowSummaryRow: View {
    let workflow: WorkflowSummary
    let store: AppStore
    let unlink: (WorkflowSummary) -> Void

    var body: some View {
        let kind = ProjectState.kind(workflow: workflow.state)
        HoverRow(action: { store.openWorkflow(workflow.workflowId) }) {
            HStack(spacing: 12) {
                StateDot(kind: kind)
                VStack(alignment: .leading, spacing: 2) {
                    Text(workflow.objective)
                        .font(.system(size: 13.5, weight: .medium))
                        .lineLimit(1)
                    Text(meta)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(1)
                }
                Spacer(minLength: 8)
                Text(ProjectState.label(workflow.state).lowercased())
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(kind == .waiting ? Theme.attention : Theme.textMuted)
                    .padding(.horizontal, 8)
                    .frame(height: 20)
                    .background(kind == .waiting ? Theme.attentionSurface : Theme.fill, in: Capsule())
                Image(systemName: "chevron.right").font(.system(size: 11)).foregroundStyle(Theme.icon)
            }
        }
        .help("Open in Workflows")
        .contextMenu { WorkflowRowMenu(workflow: workflow, store: store, unlink: unlink) }
    }

    private var meta: String {
        if let reason = workflow.reason, !reason.isEmpty { return reason }
        let updated = Stamp.relative(workflow.updatedAt ?? workflow.createdAt)
        return updated.isEmpty ? "revision \(workflow.workflowVersion)" : "revision \(workflow.workflowVersion) · \(updated)"
    }
}

struct WorkflowRowMenu: View {
    let workflow: WorkflowSummary
    let store: AppStore
    let unlink: (WorkflowSummary) -> Void

    var body: some View {
        Button("Open in Workflows") { store.openWorkflow(workflow.workflowId) }
        if let conversationId = workflow.conversationId {
            Button("Open Source Conversation") { store.openSourceConversation(conversationId) }
        }
        Divider()
        Button("Unlink from Project…", role: .destructive) { unlink(workflow) }
    }
}
