import RushDinoCore
import SwiftUI

struct PlansView: View {
    @Bindable var store: AppStore
    @State private var selectedNodeID: String?
    @State private var revisionTarget: RevisionTarget?
    @State private var actionToConfirm: String?
    @State private var tab: PlanHubTab = .node
    @State private var hubOpen = true
    @State private var zoom: CGFloat = 1
    @State private var pan: CGSize = .zero
    @Environment(\.planHubPreview) private var hubPreview

    private var plan: PlanDetail? {
        guard let plan = store.planDetail, plan.planId == store.selectedPlanID else { return nil }
        return plan
    }

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.plans.symbol, title: Destination.plans.title,
            subtitle: plan?.objective, subtitleIsName: true
        ) {
            VStack(spacing: 0) {
                if let error = store.planError {
                    ErrorBanner(message: error) { store.dismissPlanError() }
                }
                content
            }
        }
        .onAppear {
            guard let hubPreview else { return }
            tab = hubPreview.tab
            hubOpen = hubPreview.open
        }
        .task {
            await store.loadPlans()
            if store.selectedPlanID == nil, let first = store.plans.first { store.openPlan(first.planId) }
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
                guard !Task.isCancelled else { return }
                await store.loadPlans()
                if let id = store.selectedPlanID { await store.loadPlan(id) }
            }
        }
        .task(id: store.selectedPlanID) {
            guard let id = store.selectedPlanID else { return }
            selectedNodeID = nil
            zoom = 1
            pan = .zero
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

    @ViewBuilder private var content: some View {
        if let plan {
            canvas(plan)
        } else if store.planDetailLoading || (store.plans.isEmpty && store.planListLoading) {
            DinoLoader(label: "Loading plan…")
        } else {
            VStack(spacing: 8) {
                Image(systemName: Destination.plans.symbol)
                    .font(.system(size: 22))
                    .foregroundStyle(Theme.icon)
                Text("No plans yet.")
                    .font(.system(size: Theme.body, weight: .semibold))
                Text("Ask the PM in a Project chat to build one.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func canvas(_ plan: PlanDetail) -> some View {
        let model = PlanGraphModel(plan: plan)
        let selected = selection(in: model)
        return PlanCanvas(
            model: model,
            agentName: agentName,
            selectedID: selected?.id,
            zoom: $zoom,
            pan: $pan
        ) { id in
            selectedNodeID = id
            tab = .node
            hubOpen = true
        }
        .overlay(alignment: .topLeading) { notices(plan).padding(.top, 12).padding(.leading, 16) }
        .overlay(alignment: .topTrailing) { actions(plan).padding(.top, 12).padding(.trailing, 16) }
        .overlay(alignment: .bottomLeading) {
            PlanHub(
                store: store,
                plan: plan,
                model: model,
                selected: selected,
                agentName: agentName,
                sourceLabel: sourceLabel(plan),
                tab: $tab,
                open: $hubOpen,
                select: { id in
                    selectedNodeID = id
                    tab = .node
                },
                openSource: { store.openSourceConversation($0) },
                openTrace: { store.openTrace(for: $0, planID: plan.planId) },
                resume: { item in Task { await store.resumePlan(item) } }
            )
            .padding(16)
        }
    }

    /// The chosen node, else the one that needs attention, else the first.
    private func selection(in model: PlanGraphModel) -> PlanNodeItem? {
        if let selectedNodeID, let item = model.item(selectedNodeID) { return item }
        return model.items.first { $0.state == .waiting || $0.state == .running } ?? model.items.first
    }

    private func agentName(_ node: PlanNode) -> String {
        guard let id = node.agentId, !id.isEmpty else { return "Default agent" }
        return store.agents.first { $0.id == id }?.name ?? plainName(id)
    }

    @ViewBuilder private func notices(_ plan: PlanDetail) -> some View {
        if let reason = plan.reason, !reason.isEmpty {
            Label(PauseReason.explanation(reason) ?? reason, systemImage: "info.circle")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.attention)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
                .frame(maxWidth: 420, alignment: .leading)
        }
    }

    private func actions(_ plan: PlanDetail) -> some View {
        HStack(spacing: 2) {
            Text("revision-\(plan.planVersion)")
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(Theme.textMuted)
                .padding(.horizontal, 9)
                .help(plan.revisionId ?? "")
            ForEach(plan.availableActions.filter(Self.supportedActions.contains), id: \.self) { name in
                Button { requestAction(name) } label: {
                    if store.planCommandPending {
                        ProgressView().controlSize(.small)
                    } else {
                        Label(Self.title(for: name), systemImage: Self.symbol(for: name))
                    }
                }
                .buttonStyle(.ghost)
                .controlSize(.small)
                .disabled(store.planCommandPending)
            }
        }
        .padding(.horizontal, 6)
        .frame(height: 40)
        .popupSurface(radius: 14)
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

    private func sourceLabel(_ plan: PlanDetail) -> String {
        guard let id = plan.conversationId,
              let conversation = store.conversations.first(where: { $0.id == id }) else {
            return "Unknown source conversation"
        }
        return "\(conversation.source.capitalized) · \(conversation.displayTitle)"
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

    private static let supportedActions: Set<String> = ["start", "pause", "resume", "cancel", "retry", "revise", "reconcile"]

    private static func title(for action: String) -> String {
        switch action {
        case "start": "Start"
        case "pause": "Pause"
        case "resume": "Resume"
        case "cancel": "Cancel"
        case "retry": "Retry"
        case "revise": "Revise"
        case "reconcile": "Discard lost result"
        default: action.capitalized
        }
    }

    private static func symbol(for action: String) -> String {
        switch action {
        case "start", "resume", "retry": "play"
        case "pause": "pause"
        case "cancel": "stop"
        case "revise": "pencil"
        case "reconcile": "trash"
        default: "circle"
        }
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
