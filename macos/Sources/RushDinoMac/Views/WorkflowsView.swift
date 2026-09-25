import RushDinoCore
import SwiftUI

struct WorkflowsView: View {
    @Bindable var store: AppStore
    @State private var selectedNodeID: String?
    @State private var selectedSource = "all"
    @State private var revisionTarget: RevisionTarget?
    @State private var actionToConfirm: String?

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.workflowError {
                ErrorBanner(message: error) { store.dismissWorkflowError() }
            }
            HStack(spacing: 0) {
                workflowList
                    .frame(width: 300)
                    .background(Theme.panel)
                Rectangle().fill(Theme.ridge).frame(width: 1)
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task {
            await store.loadWorkflows()
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
                guard !Task.isCancelled else { return }
                await store.loadWorkflows()
                if let id = store.selectedWorkID { await store.loadWorkflow(id) }
            }
        }
        .task(id: store.selectedWorkID) {
            guard let id = store.selectedWorkID else { return }
            selectedNodeID = nil
            await store.loadWorkflow(id)
        }
        .sheet(item: $revisionTarget) { target in
            WorkflowRevisionEditor(graph: target.graph, saving: store.workflowCommandPending) { graph in
                Task {
                    if await store.sendWorkflowAction(
                        "revise",
                        workID: target.workID,
                        expectedVersion: target.expectedVersion,
                        graph: graph
                    ) {
                        revisionTarget = nil
                    }
                }
            } onCancel: {
                revisionTarget = nil
            }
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
                Task { _ = await store.sendWorkflowAction(action) }
            }
            Button(confirmationCancelTitle, role: .cancel) { actionToConfirm = nil }
        } message: {
            Text(confirmationMessage)
        }
    }

    private var workflowList: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Eyebrow(text: "Work items")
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
                    Task { await store.loadWorkflows() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.borderless)
                .help("Refresh workflows")
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)

            if store.workflows.isEmpty && store.workflowListLoading {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if store.workflows.isEmpty {
                Text("No workflows yet.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
                    .padding(16)
                Spacer(minLength: 0)
            } else {
                ScrollView {
                    LazyVStack(spacing: 6) {
                        ForEach(filteredWorkflows) { workflow in
                            Button { store.openWorkflow(workflow.workId) } label: {
                                WorkflowListRow(
                                    workflow: workflow,
                                    source: source(for: workflow),
                                    selected: store.selectedWorkID == workflow.workId
                                )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.bottom, 12)
                }
            }
        }
    }

    @ViewBuilder private var detail: some View {
        if let workflow = store.workflowDetail,
           workflow.workId == store.selectedWorkID {
            WorkflowDetailView(
                workflow: workflow,
                selectedNodeID: $selectedNodeID,
                commandPending: store.workflowCommandPending,
                sourceLabel: sourceLabel,
                openSource: { id in store.selectConversation(id: id) },
                action: requestAction
            )
        } else if store.workflowDetailLoading {
            ProgressView("Loading workflow…")
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            VStack(spacing: 10) {
                Image(systemName: "arrow.triangle.branch")
                    .font(.system(size: 25))
                    .foregroundStyle(Theme.ash)
                Text("Select a workflow")
                    .font(.system(size: Theme.body, weight: .medium))
                Text("Review its graph, progress, and results here.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func requestAction(_ action: String) {
        guard store.workflowDetail?.availableActions.contains(action) == true else { return }
        if action == "revise" {
            guard let workflow = store.workflowDetail else { return }
            revisionTarget = RevisionTarget(
                workID: workflow.workId,
                expectedVersion: workflow.workVersion,
                graph: workflow.graph
            )
        } else if action == "cancel" || action == "reconcile" {
            actionToConfirm = action
        } else {
            Task { _ = await store.sendWorkflowAction(action) }
        }
    }

    private var availableSources: [String] {
        Array(Set(store.workflows.map { source(for: $0) })).sorted()
    }

    private var confirmationTitle: String {
        actionToConfirm == "reconcile" ? "Discard the lost result?" : "Cancel this workflow?"
    }

    private var confirmationActionTitle: String {
        actionToConfirm == "reconcile" ? "Discard Lost Result" : "Cancel Workflow"
    }

    private var confirmationCancelTitle: String {
        actionToConfirm == "reconcile" ? "Keep Workflow" : "Keep Running"
    }

    private var confirmationMessage: String {
        if actionToConfirm == "reconcile" {
            return "The lost node output will be discarded. Its provider usage remains reserved because the request may have run."
        }
        return "The backend will stop this workflow when it can safely do so."
    }

    private var filteredWorkflows: [WorkflowSummary] {
        guard selectedSource != "all" else { return store.workflows }
        return store.workflows.filter { source(for: $0) == selectedSource }
    }

    private func source(for workflow: WorkflowSummary) -> String {
        guard let conversationID = workflow.conversationId,
              let conversation = store.conversations.first(where: { $0.id == conversationID }) else {
            return "unknown"
        }
        return conversation.source
    }

    private var sourceLabel: String {
        guard let id = store.workflowDetail?.conversationId,
              let conversation = store.conversations.first(where: { $0.id == id }) else {
            return "Unknown source conversation"
        }
        return "\(conversation.source.capitalized) · \(conversation.displayTitle)"
    }

    private struct RevisionTarget: Identifiable {
        var id: String { workID }
        let workID: String
        let expectedVersion: Int
        let graph: WorkflowGraph
    }
}

private struct WorkflowListRow: View {
    let workflow: WorkflowSummary
    let source: String
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(workflow.objective)
                .font(.system(size: Theme.secondary, weight: .medium))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                WorkflowStatus(state: workflow.state)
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

private struct WorkflowDetailView: View {
    let workflow: WorkflowDetail
    @Binding var selectedNodeID: String?
    let commandPending: Bool
    let sourceLabel: String
    let openSource: (String) -> Void
    let action: (String) -> Void

    private var selectedNode: WorkflowNode? {
        if let selectedNodeID, let node = workflow.graph.nodes.first(where: { $0.id == selectedNodeID }) {
            return node
        }
        return workflow.graph.nodes.first
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let reason = workflow.reason, !reason.isEmpty {
                Label(reason, systemImage: "info.circle")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.amber)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 20)
                    .padding(.vertical, 10)
            }
            if let verificationMethod = workflow.verificationMethod {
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
                    WorkflowNodeInspector(
                        node: selectedNode,
                        attempts: workflow.currentRevisionAttempts,
                        deliveries: workflow.deliveries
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
                    Text(workflow.objective)
                        .font(.system(size: Theme.title, weight: .semibold))
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        WorkflowStatus(state: workflow.state)
                        Meta(text: "version \(workflow.workVersion)")
                        if let revisionID = workflow.revisionId { Meta(text: "revision \(revisionID)") }
                    }
                }
                Spacer(minLength: 8)
                actionButtons
            }
            if let conversationID = workflow.conversationId {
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
            ForEach(workflow.availableActions.filter(Self.supportedActions.contains), id: \.self) { actionName in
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
                Text(workflow.graph.objective)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .card(fill: Theme.panel)
                if !workflow.graph.criteria.isEmpty {
                    VStack(alignment: .leading, spacing: 5) {
                        ForEach(Array(workflow.graph.criteria.enumerated()), id: \.offset) { _, criterion in
                            Label(criterion, systemImage: "checkmark.circle")
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.ash)
                        }
                    }
                    .padding(.vertical, 10)
                }
                if workflow.graph.nodes.isEmpty {
                    Meta(text: "No nodes in this revision.")
                        .padding(.top, 16)
                } else {
                    ForEach(Array(workflow.graph.nodes.enumerated()), id: \.element.id) { index, node in
                        if index > 0 {
                            Image(systemName: "arrow.down")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(Theme.ash)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 5)
                        }
                        Button { selectedNodeID = node.id } label: {
                            WorkflowNodeRow(
                                node: node,
                                attempt: workflow.currentRevisionAttempts.last(where: { $0.nodeId == node.id }),
                                selected: selectedNode?.id == node.id
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }
                HStack {
                    Meta(text: "MAX CONCURRENCY")
                    Spacer()
                    Meta(text: "\(workflow.graph.maxConcurrency)")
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

private struct WorkflowNodeRow: View {
    let node: WorkflowNode
    let attempt: WorkflowAttempt?
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(node.id).font(.system(size: Theme.secondary, weight: .semibold))
                Spacer()
                WorkflowStatus(state: attempt?.status ?? "pending")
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

private struct WorkflowNodeInspector: View {
    let node: WorkflowNode
    let attempts: [WorkflowAttempt]
    let deliveries: [WorkflowDelivery]?

    private var nodeAttempts: [WorkflowAttempt] { attempts.filter { $0.nodeId == node.id } }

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

                Rectangle().fill(Theme.ridge).frame(height: 1).padding(.vertical, 2)
                Eyebrow(text: "Result delivery")
                if let deliveries {
                    if deliveries.isEmpty {
                        Meta(text: "No result deliveries reported.")
                    } else {
                        ForEach(deliveries) { delivery in
                            deliveryCard(delivery)
                        }
                    }
                } else {
                    Meta(text: "Delivery status not reported.")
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

    private func attemptCard(_ attempt: WorkflowAttempt) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack {
                WorkflowStatus(state: attempt.status)
                Spacer()
                if let startedAt = attempt.startedAt { Meta(text: shortTime(startedAt)) }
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

    private func deliveryCard(_ delivery: WorkflowDelivery) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Text(delivery.channel?.capitalized ?? "Unknown channel")
                    .font(.system(size: Theme.micro, weight: .medium))
                WorkflowStatus(state: delivery.status)
                Spacer(minLength: 4)
                if let createdAt = delivery.createdAt { Meta(text: shortTime(createdAt)) }
            }
            if let error = delivery.error, !error.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.brick)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.ink)
    }
}

private struct WorkflowStatus: View {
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

private struct WorkflowRevisionEditor: View {
    @State private var graph: WorkflowGraph
    @State private var criteriaText: String
    let saving: Bool
    let save: (WorkflowGraph) -> Void
    let onCancel: () -> Void

    init(
        graph: WorkflowGraph,
        saving: Bool,
        save: @escaping (WorkflowGraph) -> Void,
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
                    Text("Revise workflow").font(.system(size: Theme.title, weight: .semibold))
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
                        graph.nodes.append(WorkflowNode(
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
