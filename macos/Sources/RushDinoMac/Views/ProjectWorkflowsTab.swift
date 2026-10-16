import RushDinoCore
import SwiftUI

/// Workflows tab: every workflow linked to the Project, filtered and searched.
@MainActor
struct ProjectWorkflowsTab: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    let workflows: [WorkflowSummary]
    let unlink: (WorkflowSummary) -> Void

    @State private var filter: WorkflowBucket?
    @State private var query = ""

    private var filtered: [WorkflowSummary] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return workflows.filter { workflow in
            (filter == nil || WorkflowBucket(state: workflow.state) == filter)
                && (needle.isEmpty
                    || workflow.objective.localizedCaseInsensitiveContains(needle)
                    || workflow.workflowId.localizedCaseInsensitiveContains(needle))
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                SegmentedControl(
                    label: "Filter",
                    selection: $filter,
                    options: [nil] + WorkflowBucket.allCases.map(Optional.some),
                    title: { $0?.title ?? "All" }
                )
                .controlSize(.small)
                .fixedSize()
                Spacer(minLength: 8)
                SearchPill(prompt: "Search workflows", text: $query)
            }
            .padding(.horizontal, 24)
            .padding(.top, 14)
            ScrollView {
                VStack(spacing: 0) {
                    if workflows.isEmpty {
                        EmptyNote(
                            symbol: "arrow.triangle.branch", title: "No workflows yet",
                            message: "Link an existing workflow, or start a chat and ask the assistant to plan work for \(project.name)."
                        )
                    } else if filtered.isEmpty {
                        EmptyNote(symbol: "magnifyingglass", title: "No workflows match", message: "Try another filter.")
                    }
                    ForEach(Array(filtered.enumerated()), id: \.element.id) { index, workflow in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        WorkflowListRow(workflow: workflow, store: store, unlink: unlink)
                    }
                }
                .padding(.horizontal, 24)
                .padding(.bottom, 24)
            }
        }
    }
}

private struct WorkflowListRow: View {
    let workflow: WorkflowSummary
    let store: AppStore
    let unlink: (WorkflowSummary) -> Void

    var body: some View {
        let kind = ProjectState.kind(workflow: workflow.state)
        HoverRow(action: { store.openWorkflow(workflow.workflowId) }) {
            HStack(spacing: 14) {
                HStack(spacing: 8) {
                    StateDot(kind: kind)
                    Text(ProjectState.label(workflow.state))
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textMuted)
                }
                .frame(width: 128, alignment: .leading)
                VStack(alignment: .leading, spacing: 3) {
                    Text(workflow.objective)
                        .font(.system(size: 13.5, weight: .medium))
                        .lineLimit(1)
                    HStack(spacing: 8) {
                        Text("revision \(workflow.workflowVersion)")
                        if let reason = workflow.reason, !reason.isEmpty {
                            Text("·").opacity(0.55)
                            Text(reason)
                                .foregroundStyle(kind == .failed ? Theme.danger : Theme.attention)
                                .lineLimit(1)
                        }
                    }
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                }
                Spacer(minLength: 12)
                Text(Stamp.relative(workflow.updatedAt ?? workflow.createdAt))
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                Image(systemName: "chevron.right").font(.system(size: 11)).foregroundStyle(Theme.icon)
            }
        }
        .help("Open in Workflows")
        .contextMenu { WorkflowRowMenu(workflow: workflow, store: store, unlink: unlink) }
    }
}
