import RushDinoCore
import SwiftUI

struct PlansView: View {
    @Bindable var store: AppStore
    @State private var selectedNodeID: String?
    @State private var selectedSource = "all"
    @State private var revisionTarget: RevisionTarget?
    @State private var actionToConfirm: String?
    @State private var hubTab: PlanHubTab = .plans
    @State private var hubOpen = true

    var body: some View {
        PagePanel {
            if let error = store.planError {
                ErrorBanner(message: error) { store.dismissPlanError() }
            }
            pageHeader
        } content: {
            detail
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .task {
            await store.loadPlans()
            if store.selectedPlanID == nil, let first = store.plans.first {
                store.openPlan(first.planId)
            }
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
                guard !Task.isCancelled else { return }
                await store.loadPlans()
                if let id = store.selectedPlanID {
                    await store.loadPlan(id)
                } else if let first = store.plans.first {
                    store.openPlan(first.planId)
                }
            }
        }
        .task(id: store.selectedPlanID) {
            guard let id = store.selectedPlanID else { return }
            selectedNodeID = nil
            hubTab = .plans
            await store.loadPlan(id)
        }
        .sheet(item: $revisionTarget) { target in
            PlanRevisionEditor(graph: target.graph, saving: store.planCommandPending) { graph in
                Task {
                    if await store.sendPlanAction(
                        "revise",
                        planID: target.planID,
                        expectedVersion: target.expectedVersion,
                        graph: graph
                    ) {
                        revisionTarget = nil
                    }
                }
            } onCancel: {
                revisionTarget = nil
            }
            .hintHost()
            .frame(minWidth: 640, minHeight: 600)
        }
        .confirmationDialog(
            confirmationTitle,
            isPresented: Binding(
                get: { actionToConfirm != nil },
                set: { if !$0 { actionToConfirm = nil } }
            ),
            titleVisibility: .visible
        ) {
            Button(confirmationActionTitle, role: .destructive) {
                guard let action = actionToConfirm else { return }
                actionToConfirm = nil
                Task { _ = await store.sendPlanAction(action) }
            }
            Button(confirmationCancelTitle, role: .cancel) { actionToConfirm = nil }
        } message: {
            Text(confirmationMessage)
        }
    }

    private var pageHeader: some View {
        HStack(spacing: 12) {
            AppIcon(.plans, size: 16)
                .foregroundStyle(Theme.textMuted)
            Text(Destination.plans.title)
                .font(.system(size: Theme.secondary, weight: .medium))
                .foregroundStyle(Theme.textMuted)
            AppIcon(.chevR, size: 12)
                .foregroundStyle(Theme.textMuted)
            Text(currentTitle)
                .font(.system(size: Theme.secondary, weight: .semibold))
                .foregroundStyle(Theme.text)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer()
            Button {
                Task { await store.loadPlans() }
            } label: {
                AppIcon(.refresh, size: 16)
            }
            .buttonStyle(.icon)
            .hoverHint("Refresh plans")
            .accessibilityLabel("Refresh plans")
        }
        .pagePadding()
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
    }

    @ViewBuilder private var detail: some View {
        if let plan = store.planDetail,
           plan.planId == store.selectedPlanID {
            PlanDetailView(
                plan: plan,
                selectedNodeID: $selectedNodeID,
                commandPending: store.planCommandPending,
                plans: filteredPlans,
                availableSources: availableSources,
                selectedSource: $selectedSource,
                sourceFor: { source(for: $0) },
                sourceLabel: sourceLabel,
                openSource: { id in store.openSourceConversation(id) },
                openTrace: { attempt in store.openTrace(for: attempt, planID: plan.planId) },
                action: requestAction,
                openPlan: { store.openPlan($0) },
                resumePlan: { AnyView(resumeButton($0)) },
                hubTab: $hubTab,
                hubOpen: $hubOpen
            )
        } else if !store.plans.isEmpty {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if store.planDetailLoading {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Loading plan…").font(.system(size: Theme.secondary))
                        }
                    }
                    PlanSelectionList(plans: filteredPlans, selectedPlanID: store.selectedPlanID,
                                      availableSources: availableSources, selectedSource: $selectedSource,
                                      sourceFor: { source(for: $0) }, openPlan: { store.openPlan($0) },
                                      resumePlan: { AnyView(resumeButton($0)) })
                }
                .frame(maxWidth: 680, alignment: .leading)
                .pagePadding()
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if store.planDetailLoading || store.planListLoading {
            DinoLoader(label: "Loading plans…")
        } else {
            VStack(spacing: 10) {
                AppIcon(.plans, size: 25)
                    .foregroundStyle(Theme.textMuted)
                Text(store.plans.isEmpty ? "No plans yet" : "Select a plan")
                    .font(.system(size: Theme.body, weight: .medium))
                Text(store.plans.isEmpty ? "Plans created by the team will appear here." : "Choose a plan to view its dependency graph.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// One-click recovery for a system-paused plan, right in the list.
    @ViewBuilder private func resumeButton(_ plan: PlanSummary) -> some View {
        if plan.state == "waiting_for_input", plan.reason != PauseReason.paused, PauseReason.label(plan.reason) != nil {
            if store.killSwitchEngaged && plan.reason == PauseReason.killSwitch {
                Button("Turn On") { Task { await store.setKillSwitch(engaged: false) } }
                    .controlSize(.mini)
                    .disabled(store.killSwitchPending)
                    .help("Turn the master switch on; it resumes the plans it paused")
            } else {
                Button("Resume") { Task { await store.resumePlan(plan) } }
                    .controlSize(.mini)
                    .disabled(store.planCommandPending || store.killSwitchEngaged)
                    .help(store.killSwitchEngaged ? "Turn the master switch on first" : "Resume this plan")
            }
        }
    }

    private func requestAction(_ action: String) {
        guard store.planDetail?.availableActions.contains(action) == true else { return }
        if action == "revise" {
            guard let plan = store.planDetail else { return }
            revisionTarget = RevisionTarget(
                planID: plan.planId,
                expectedVersion: plan.planVersion,
                graph: plan.graph
            )
        } else if action == "cancel" || action == "reconcile" {
            actionToConfirm = action
        } else {
            Task { _ = await store.sendPlanAction(action) }
        }
    }

    private var availableSources: [String] {
        Array(Set(store.plans.map { source(for: $0) })).sorted()
    }

    private var currentTitle: String {
        store.planDetail?.objective
            ?? store.plans.first(where: { $0.planId == store.selectedPlanID })?.objective
            ?? "Plan graph"
    }

    private var confirmationTitle: String {
        actionToConfirm == "reconcile" ? "Discard the lost result?" : "Cancel this plan?"
    }

    private var confirmationActionTitle: String {
        actionToConfirm == "reconcile" ? "Discard Lost Result" : "Cancel Plan"
    }

    private var confirmationCancelTitle: String {
        actionToConfirm == "reconcile" ? "Keep Plan" : "Keep Running"
    }

    private var confirmationMessage: String {
        if actionToConfirm == "reconcile" {
            return "The lost node output will be discarded. Its provider usage remains reserved because the request may have run."
        }
        return "The backend will stop this plan when it can safely do so."
    }

    private var filteredPlans: [PlanSummary] {
        guard selectedSource != "all" else { return store.plans }
        return store.plans.filter { source(for: $0) == selectedSource }
    }

    private func source(for plan: PlanSummary) -> String {
        guard let conversationID = plan.conversationId,
              let conversation = store.conversations.first(where: { $0.id == conversationID }) else {
            return "unknown"
        }
        return conversation.source
    }

    private var sourceLabel: String {
        guard let id = store.planDetail?.conversationId,
              let conversation = store.conversations.first(where: { $0.id == id }) else {
            return "Unknown source conversation"
        }
        return "\(conversation.source.capitalized) · \(conversation.displayTitle)"
    }

    private struct RevisionTarget: Identifiable {
        var id: String { planID }
        let planID: String
        let expectedVersion: Int
        let graph: PlanGraph
    }

}

struct PlanStatus: View {
    let state: String

    private var tone: Tone {
        switch state.lowercased() {
        case "completed", "succeeded", "verified", "done": .success
        case "failed", "blocked", "cancelled": .danger
        case "running", "executing", "sending": .live
        case "waiting_for_input", "awaiting_approval": .attention
        default: .neutral
        }
    }

    var body: some View {
        StatusBadge(text: state.replacingOccurrences(of: "_", with: " "), tone: tone)
    }
}

private struct PlanRevisionEditor: View {
    @State private var graph: PlanGraph
    @State private var criteriaText: String
    let saving: Bool
    let save: (PlanGraph) -> Void
    let onCancel: () -> Void

    init(
        graph: PlanGraph,
        saving: Bool,
        save: @escaping (PlanGraph) -> Void,
        onCancel: @escaping () -> Void
    ) {
        _graph = State(initialValue: graph)
        _criteriaText = State(initialValue: graph.criteria.joined(separator: "\n"))
        self.saving = saving
        self.save = save
        self.onCancel = onCancel
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Revise plan").font(.system(size: Theme.title, weight: .semibold))
                    Meta(text: "Creates a new graph revision")
                }
                Spacer()
                Button("Cancel", action: onCancel).keyboardShortcut(.cancelAction)
                Button("Save revision") {
                    graph.criteria = criteriaText.split(whereSeparator: \.isNewline)
                        .map { $0.trimmingCharacters(in: .whitespaces) }
                        .filter { !$0.isEmpty }
                    save(graph)
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(saving || graph.objective.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            Form {
                Section("Outcome") {
                    TextField("Objective", text: $graph.objective, axis: .vertical)
                    TextField("Acceptance criteria, one per line", text: $criteriaText, axis: .vertical)
                        .lineLimit(2...5)
                }
                Section("Nodes") {
                    ForEach($graph.nodes) { $node in
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(node.id).font(.system(size: Theme.secondary, weight: .semibold))
                                Spacer()
                                Button(role: .destructive) {
                                    let removedID = node.id
                                    graph.nodes.removeAll { $0.id == removedID }
                                    for index in graph.nodes.indices {
                                        graph.nodes[index].dependsOn.removeAll { $0 == removedID }
                                    }
                                } label: {
                                    AppIcon(.trash, size: 16)
                                }
                                .buttonStyle(.icon)
                                .hoverHint("Remove node")
                                .accessibilityLabel("Remove node")
                            }
                            TextField("Instructions", text: $node.instructions, axis: .vertical)
                                .lineLimit(2...6)
                            TextField(
                                "Dependencies (comma separated node IDs)",
                                text: Binding(
                                    get: { node.dependsOn.joined(separator: ", ") },
                                    set: {
                                        node.dependsOn = $0.split(separator: ",")
                                            .map { $0.trimmingCharacters(in: .whitespaces) }
                                            .filter { !$0.isEmpty }
                                    }
                                )
                            )
                            Meta(text: "\(node.capability) · \(node.timeoutSeconds)s · up to \(node.maxAttempts) attempts")
                        }
                        .padding(.vertical, 5)
                    }
                    Button {
                        let ids = Set(graph.nodes.map(\.id))
                        var suffix = graph.nodes.count + 1
                        while ids.contains("step-\(suffix)") { suffix += 1 }
                        graph.nodes.append(PlanNode(
                            id: "step-\(suffix)",
                            instructions: "",
                            capability: "agent",
                            agentId: nil,
                            dependsOn: graph.nodes.last.map { [$0.id] } ?? [],
                            inputs: [],
                            outputs: [],
                            timeoutSeconds: 300,
                            maxAttempts: 1
                        ))
                    } label: {
                        Label("Add node", icon: .plus)
                    }
                }
            }
        }
        .padding(20)
        .background(Theme.canvas)
    }
}
