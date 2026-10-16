import RushDinoCore
import SwiftUI

struct WorkflowsView: View {
    @Bindable var store: AppStore
    @State private var selectedNodeID: String?
    @State private var revisionTarget: RevisionTarget?
    @State private var templateWorkflow: WorkflowDetail?
    @State private var actionToConfirm: String?
    @State private var tab: WorkflowHubTab = .node
    @State private var hubOpen = true
    @State private var zoom: CGFloat = 1
    @State private var pan: CGSize = .zero
    @Environment(\.workflowHubPreview) private var hubPreview

    private var workflow: WorkflowDetail? {
        guard let workflow = store.workflowDetail, workflow.workflowId == store.selectedWorkflowID else { return nil }
        return workflow
    }

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.workflows.symbol, title: Destination.workflows.title,
            subtitle: workflow?.objective, subtitleIsName: true
        ) {
            VStack(spacing: 0) {
                if let error = store.workflowError {
                    ErrorBanner(message: error) { store.dismissWorkflowError() }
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
            await store.loadWorkflows()
            if store.selectedWorkflowID == nil, let first = store.workflows.first { store.openWorkflow(first.workflowId) }
            while !Task.isCancelled {
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
                guard !Task.isCancelled else { return }
                await store.loadWorkflows()
                if let id = store.selectedWorkflowID { await store.loadWorkflow(id) }
            }
        }
        .task(id: store.selectedWorkflowID) {
            guard let id = store.selectedWorkflowID else { return }
            selectedNodeID = nil
            zoom = 1
            pan = .zero
            await store.loadWorkflow(id)
        }
        .sheet(item: $revisionTarget) { target in
            WorkflowRevisionEditor(graph: target.graph, saving: store.workflowCommandPending) { graph in
                Task {
                    if await store.sendWorkflowAction(
                        "revise",
                        workflowID: target.workflowID,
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
                Task { _ = await store.sendWorkflowAction(action) }
            }
            Button(confirmationCancelTitle, role: .cancel) { actionToConfirm = nil }
        } message: {
            Text(confirmationMessage)
        }
    }

    @ViewBuilder private var content: some View {
        if let workflow {
            canvas(workflow)
        } else if store.workflowDetailLoading || (store.workflows.isEmpty && store.workflowListLoading) {
            DinoLoader(label: "Loading workflow…")
        } else {
            VStack(spacing: 8) {
                Image(systemName: Destination.workflows.symbol)
                    .font(.system(size: 22))
                    .foregroundStyle(Theme.icon)
                Text("No workflows yet.")
                    .font(.system(size: Theme.body, weight: .semibold))
                Text("Ask the PM in a Project chat to build one.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func canvas(_ workflow: WorkflowDetail) -> some View {
        let model = WorkflowGraphModel(workflow: workflow)
        let selected = selection(in: model)
        return WorkflowCanvas(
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
        .overlay(alignment: .topLeading) { notices(workflow).padding(.top, 12).padding(.leading, 16) }
        .overlay(alignment: .topTrailing) { actions(workflow).padding(.top, 12).padding(.trailing, 16) }
        .overlay(alignment: .bottomLeading) {
            WorkflowHub(
                store: store,
                workflow: workflow,
                model: model,
                selected: selected,
                agentName: agentName,
                sourceLabel: sourceLabel(workflow),
                tab: $tab,
                open: $hubOpen,
                select: { id in
                    selectedNodeID = id
                    tab = .node
                },
                openSource: { store.openSourceConversation($0) },
                openTrace: { store.openTrace(for: $0, workflowID: workflow.workflowId) },
                resume: { item in Task { await store.resumeWorkflow(item) } }
            )
            .padding(16)
        }
    }

    /// The chosen node, else the one that needs attention, else the first.
    private func selection(in model: WorkflowGraphModel) -> WorkflowNodeItem? {
        if let selectedNodeID, let item = model.item(selectedNodeID) { return item }
        return model.items.first { $0.state == .waiting || $0.state == .running } ?? model.items.first
    }

    private func agentName(_ node: WorkflowNode) -> String {
        guard let id = node.agentId, !id.isEmpty else { return "Default agent" }
        return store.agents.first { $0.id == id }?.name ?? plainName(id)
    }

    @ViewBuilder private func notices(_ workflow: WorkflowDetail) -> some View {
        if let reason = workflow.reason, !reason.isEmpty {
            Label(PauseReason.explanation(reason) ?? reason, systemImage: "info.circle")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.attention)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
                .frame(maxWidth: 420, alignment: .leading)
        }
    }

    private func actions(_ workflow: WorkflowDetail) -> some View {
        HStack(spacing: 2) {
            Text("revision-\(workflow.workflowVersion)")
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(Theme.textMuted)
                .padding(.horizontal, 9)
                .help(workflow.revisionId ?? "")
            ForEach(workflow.availableActions.filter(Self.supportedActions.contains), id: \.self) { name in
                Button { requestAction(name) } label: {
                    if store.workflowCommandPending {
                        ProgressView().controlSize(.small)
                    } else {
                        Label(Self.title(for: name), systemImage: Self.symbol(for: name))
                    }
                }
                .buttonStyle(.ghost)
                .controlSize(.small)
                .disabled(store.workflowCommandPending)
            }
            if workflow.graph.schemaVersion == 3, workflow.projectId != nil {
                Button {
                    templateWorkflow = workflow
                } label: {
                    Label("Templates", systemImage: "square.stack.3d.up")
                }
                .buttonStyle(.ghost)
                .controlSize(.small)
                .disabled(store.workflowCommandPending)
                .sheet(item: $templateWorkflow) { target in
                    WorkflowTemplatesSheet(store: store, workflow: target)
                        .hintHost()
                }
            }
        }
        .padding(.horizontal, 6)
        .frame(height: 40)
        .popupSurface(radius: Theme.Radius.lg)
    }

    private func requestAction(_ action: String) {
        guard store.workflowDetail?.availableActions.contains(action) == true else { return }
        if action == "revise" {
            guard let workflow = store.workflowDetail else { return }
            revisionTarget = RevisionTarget(
                workflowID: workflow.workflowId,
                expectedVersion: workflow.workflowVersion,
                graph: workflow.graph
            )
        } else if action == "cancel" || action == "reconcile" {
            actionToConfirm = action
        } else {
            Task { _ = await store.sendWorkflowAction(action) }
        }
    }

    private func sourceLabel(_ workflow: WorkflowDetail) -> String {
        guard let id = workflow.conversationId,
              let conversation = store.conversations.first(where: { $0.id == id }) else {
            return "Unknown source conversation"
        }
        return "\(conversation.source.capitalized) · \(conversation.displayTitle)"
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
        var id: String { workflowID }
        let workflowID: String
        let expectedVersion: Int
        let graph: WorkflowGraph
    }
}

struct WorkflowStatus: View {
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
