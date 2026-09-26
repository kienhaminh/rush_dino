import RushDinoCore
import SwiftUI

struct PlansView: View {
    @Bindable var store: AppStore
    @State private var selectedNodeID: String?
    @State private var selectedSource = "all"
    @State private var revisionTarget: RevisionTarget?
    @State private var actionToConfirm: String?

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.planError {
                ErrorBanner(message: error) { store.dismissPlanError() }
            }
            HStack(spacing: 0) {
                planList
                    .frame(width: 300)
                    .background(Theme.panel)
                Rectangle().fill(Theme.ridge).frame(width: 1)
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task {
            await store.loadPlans()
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

    private var planList: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Eyebrow(text: "Plan items")
                Spacer()
                Picker("Source", selection: $selectedSource) {
                    Text("All sources").tag("all")
                    ForEach(availableSources, id: \.self) { source in
                        Text(source.capitalized).tag(source)
                    }
                }
                .labelsHidden()
                .pickerStyle(.menu)
                .controlSize(.small)
                Button {
                    Task { await store.loadPlans() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.borderless)
                .hoverHint("Refresh plans")
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)

            if store.plans.isEmpty && store.planListLoading {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if store.plans.isEmpty {
                Text("No plans yet.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
                    .padding(16)
                Spacer(minLength: 0)
            } else {
                ScrollView {
                    LazyVStack(spacing: 6) {
                        ForEach(filteredPlans) { plan in
                            Button { store.openPlan(plan.planId) } label: {
                                PlanListRow(
                                    plan: plan,
                                    source: source(for: plan),
                                    selected: store.selectedPlanID == plan.planId
                                )
                            }
                            .buttonStyle(.plain)
                            .overlay(alignment: .bottomTrailing) { resumeButton(plan).padding(8) }
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.bottom, 12)
                }
            }
        }
    }

    @ViewBuilder private var detail: some View {
        if let plan = store.planDetail,
           plan.planId == store.selectedPlanID {
            PlanDetailView(
                plan: plan,
                selectedNodeID: $selectedNodeID,
                commandPending: store.planCommandPending,
                sourceLabel: sourceLabel,
                openSource: { id in store.selectConversation(id: id) },
                openTrace: { attempt in store.openTrace(for: attempt, planID: plan.planId) },
                action: requestAction
            )
        } else if store.planDetailLoading {
            ProgressView("Loading plan…")
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            VStack(spacing: 10) {
                Image(systemName: "arrow.triangle.branch")
                    .font(.system(size: 25))
                    .foregroundStyle(Theme.ash)
                Text("Select a plan")
                    .font(.system(size: Theme.body, weight: .medium))
                Text("Review its graph, progress, and results here.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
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

private struct PlanListRow: View {
    let plan: PlanSummary
    let source: String
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(plan.objective)
                .font(.system(size: Theme.secondary, weight: .medium))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                PlanStatus(state: plan.state)
                if let label = PauseReason.label(plan.reason) {
                    PauseBadge(text: label, tint: plan.reason == PauseReason.paused ? Theme.ash : Theme.brick)
                }
                Meta(text: "· \(source.capitalized)").lineLimit(1)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: selected ? Theme.muted : .clear)
        .contentShape(Rectangle())
    }
}

private struct PlanDetailView: View {
    let plan: PlanDetail
    @Binding var selectedNodeID: String?
    let commandPending: Bool
    let sourceLabel: String
    let openSource: (String) -> Void
    let openTrace: (PlanAttempt) -> Void
    let action: (String) -> Void

    private var selectedNode: PlanNode? {
        if let selectedNodeID, let node = plan.graph.nodes.first(where: { $0.id == selectedNodeID }) {
            return node
        }
        return plan.graph.nodes.first
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let reason = plan.reason, !reason.isEmpty {
                Label(PauseReason.explanation(reason) ?? reason, systemImage: "info.circle")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.amber)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 20)
                    .padding(.vertical, 10)
            }
            if let verificationMethod = plan.verificationMethod {
                Label(verificationLabel(verificationMethod), systemImage: "quote.bubble")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.ash)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 20)
                    .padding(.bottom, 10)
            }
            HStack(spacing: 0) {
                graph
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                Rectangle().fill(Theme.ridge).frame(width: 1)
                if let selectedNode {
                    PlanNodeInspector(
                        node: selectedNode,
                        attempts: plan.currentRevisionAttempts,
                        openTrace: openTrace
                    )
                        .frame(width: 330)
                }
            }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 7) {
                    Text(plan.objective)
                        .font(.system(size: Theme.title, weight: .semibold))
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        PlanStatus(state: plan.state)
                        Meta(text: "version \(plan.planVersion)")
                        if let revisionID = plan.revisionId { Meta(text: "revision \(revisionID)") }
                    }
                }
                Spacer(minLength: 8)
                actionButtons
            }
            if let conversationID = plan.conversationId {
                Button { openSource(conversationID) } label: {
                    Label(sourceLabel, systemImage: "bubble.left")
                        .font(.system(size: Theme.micro, design: .monospaced))
                }
                .buttonStyle(.borderless)
                .foregroundStyle(Theme.ash)
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.ridge).frame(height: 1) }
    }

    private func verificationLabel(_ method: String) -> String {
        if method == "model_assessed_with_source_quotes" {
            return "Completion verification: model assessment with source quotes"
        }
        return "Completion verification: \(method.replacingOccurrences(of: "_", with: " "))"
    }

    private var actionButtons: some View {
        HStack(spacing: 6) {
            ForEach(plan.availableActions.filter(Self.supportedActions.contains), id: \.self) { actionName in
                Button { action(actionName) } label: {
                    if commandPending {
                        ProgressView().controlSize(.small)
                    } else {
                        Label(Self.title(for: actionName), systemImage: Self.symbol(for: actionName))
                    }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(commandPending)
            }
        }
    }

    private var graph: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                Eyebrow(text: "Graph")
                    .padding(.bottom, 10)
                Text(plan.graph.objective)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .card(fill: Theme.panel)
                if !plan.graph.criteria.isEmpty {
                    VStack(alignment: .leading, spacing: 5) {
                        ForEach(Array(plan.graph.criteria.enumerated()), id: \.offset) { _, criterion in
                            Label(criterion, systemImage: "checkmark.circle")
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.ash)
                        }
                    }
                    .padding(.vertical, 10)
                }
                if plan.graph.nodes.isEmpty {
                    Meta(text: "No nodes in this revision.")
                        .padding(.top, 16)
                } else {
                    ForEach(Array(plan.graph.nodes.enumerated()), id: \.element.id) { index, node in
                        if index > 0 {
                            Image(systemName: "arrow.down")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(Theme.ash)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 5)
                        }
                        Button { selectedNodeID = node.id } label: {
                            PlanNodeRow(
                                node: node,
                                attempt: plan.currentRevisionAttempts.last(where: { $0.nodeId == node.id }),
                                selected: selectedNode?.id == node.id
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }
                HStack {
                    Meta(text: "MAX CONCURRENCY")
                    Spacer()
                    Meta(text: "\(plan.graph.maxConcurrency)")
                }
                .padding(.top, 14)
            }
            .padding(18)
        }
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
        case "start": "play.fill"
        case "pause": "pause.fill"
        case "resume": "play.fill"
        case "cancel": "stop.fill"
        case "retry": "arrow.clockwise"
        case "revise": "pencil"
        case "reconcile": "trash"
        default: "circle"
        }
    }
}

private struct PlanNodeRow: View {
    let node: PlanNode
    let attempt: PlanAttempt?
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(node.id).font(.system(size: Theme.secondary, weight: .semibold))
                Spacer()
                PlanStatus(state: attempt?.status ?? "pending")
            }
            Text(node.instructions)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.ash)
                .lineLimit(3)
                .frame(maxWidth: .infinity, alignment: .leading)
            if !node.dependsOn.isEmpty {
                HStack(spacing: 5) {
                    Image(systemName: "arrow.turn.down.right")
                    Text("Depends on \(node.dependsOn.joined(separator: ", "))")
                }
                .font(.system(size: Theme.micro, design: .monospaced))
                .foregroundStyle(Theme.ash)
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: selected ? Theme.muted : Theme.panel)
    }
}

private struct PlanNodeInspector: View {
    let node: PlanNode
    let attempts: [PlanAttempt]
    let openTrace: (PlanAttempt) -> Void

    private var nodeAttempts: [PlanAttempt] { attempts.filter { $0.nodeId == node.id } }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Eyebrow(text: "Node inspector")
                Text(node.id).font(.system(size: Theme.title, weight: .semibold))
                Text(node.instructions)
                    .font(.system(size: Theme.secondary))
                    .fixedSize(horizontal: false, vertical: true)
                labeled("Capability", node.capability)
                labeled("Agent", node.agentId ?? "default")
                labeled("Dependencies", node.dependsOn.isEmpty ? "None" : node.dependsOn.joined(separator: ", "))
                labeled("Inputs", node.inputs.isEmpty ? "None" : node.inputs.joined(separator: ", "))
                labeled("Outputs", node.outputs.isEmpty ? "None" : node.outputs.joined(separator: ", "))
                labeled("Time limit", "\(node.timeoutSeconds)s · \(node.maxAttempts) attempts")

                Rectangle().fill(Theme.ridge).frame(height: 1).padding(.vertical, 2)
                Eyebrow(text: "Attempts · \(nodeAttempts.count)")
                if nodeAttempts.isEmpty {
                    Meta(text: "No attempts yet.")
                } else {
                    ForEach(nodeAttempts) { attempt in
                        attemptCard(attempt)
                    }
                }

            }
            .padding(18)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Theme.panel.opacity(0.45))
    }

    private func labeled(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Meta(text: title.uppercased())
            Text(value).font(.system(size: Theme.micro)).textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func attemptCard(_ attempt: PlanAttempt) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack {
                PlanStatus(state: attempt.status)
                Spacer()
                if let startedAt = attempt.startedAt { Meta(text: shortTime(startedAt)) }
                if attempt.traceId != nil {
                    Button { openTrace(attempt) } label: {
                        Image(systemName: "point.3.connected.trianglepath.dotted")
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(Theme.ash)
                    }
                    .buttonStyle(.plain)
                    .hoverHint("Open trace")
                }
            }
            if let error = attempt.error, !error.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.brick)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let output = attempt.output, !output.isEmpty {
                Text(output)
                    .font(.system(size: Theme.micro))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.ink)
    }

}

struct PlanStatus: View {
    let state: String

    private var tint: Color {
        switch state.lowercased() {
        case "completed", "succeeded", "verified", "done": Theme.moss
        case "failed", "blocked", "cancelled": Theme.brick
        case "running", "executing", "waiting_for_input", "pending", "sending", "unknown": Theme.amber
        default: Theme.ash
        }
    }

    var body: some View {
        Text(state.replacingOccurrences(of: "_", with: " ").uppercased())
            .font(.system(size: 9, weight: .semibold, design: .monospaced))
            .tracking(0.5)
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(tint.opacity(0.1), in: RoundedRectangle(cornerRadius: 4))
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
                                    Image(systemName: "trash")
                                }
                                .buttonStyle(.borderless)
                                .hoverHint("Remove node")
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
                        Label("Add node", systemImage: "plus")
                    }
                }
            }
        }
        .padding(20)
        .background(Theme.ink)
    }
}
