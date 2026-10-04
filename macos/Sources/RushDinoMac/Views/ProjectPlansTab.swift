import RushDinoCore
import SwiftUI

/// Plans tab: every plan linked to the Project, filtered and searched.
@MainActor
struct ProjectPlansTab: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    let plans: [PlanSummary]
    let unlink: (PlanSummary) -> Void

    @State private var filter: PlanBucket?
    @State private var query = ""

    private var filtered: [PlanSummary] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return plans.filter { plan in
            (filter == nil || PlanBucket(state: plan.state) == filter)
                && (needle.isEmpty
                    || plan.objective.localizedCaseInsensitiveContains(needle)
                    || plan.planId.localizedCaseInsensitiveContains(needle))
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                SegmentedControl(
                    label: "Filter",
                    selection: $filter,
                    options: [nil] + PlanBucket.allCases.map(Optional.some),
                    title: { $0?.title ?? "All" }
                )
                .controlSize(.small)
                .fixedSize()
                Spacer(minLength: 8)
                SearchPill(prompt: "Search plans", text: $query)
            }
            .padding(.horizontal, 24)
            .padding(.top, 14)
            ScrollView {
                VStack(spacing: 0) {
                    if plans.isEmpty {
                        EmptyNote(
                            symbol: "arrow.triangle.branch", title: "No plans yet",
                            message: "Link an existing plan, or start a chat and ask the assistant to plan work for \(project.name)."
                        )
                    } else if filtered.isEmpty {
                        EmptyNote(symbol: "magnifyingglass", title: "No plans match", message: "Try another filter.")
                    }
                    ForEach(Array(filtered.enumerated()), id: \.element.id) { index, plan in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        PlanListRow(plan: plan, store: store, unlink: unlink)
                    }
                }
                .padding(.horizontal, 24)
                .padding(.bottom, 24)
            }
        }
    }
}

private struct PlanListRow: View {
    let plan: PlanSummary
    let store: AppStore
    let unlink: (PlanSummary) -> Void

    var body: some View {
        let kind = ProjectState.kind(plan: plan.state)
        HoverRow(action: { store.openPlan(plan.planId) }) {
            HStack(spacing: 14) {
                HStack(spacing: 8) {
                    StateDot(kind: kind)
                    Text(ProjectState.label(plan.state))
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textMuted)
                }
                .frame(width: 128, alignment: .leading)
                VStack(alignment: .leading, spacing: 3) {
                    Text(plan.objective)
                        .font(.system(size: 13.5, weight: .medium))
                        .lineLimit(1)
                    HStack(spacing: 8) {
                        Text("revision \(plan.planVersion)")
                        if let reason = plan.reason, !reason.isEmpty {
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
                Text(Stamp.relative(plan.updatedAt ?? plan.createdAt))
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                Image(systemName: "chevron.right").font(.system(size: 11)).foregroundStyle(Theme.icon)
            }
        }
        .help("Open in Plans")
        .contextMenu { PlanRowMenu(plan: plan, store: store, unlink: unlink) }
    }
}
