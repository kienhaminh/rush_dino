import RushDinoCore
import SwiftUI

/// Agents screen: list on the left, the selected agent beside it. The
/// main-agent chat panel is window-level, see `MainAgentChatPanel`.
struct AgentsView: View {
    @Bindable var store: AppStore
    @State private var editorTarget: AgentEditorTarget?
    @State private var pendingDelete: AgentSummary?
    @State private var filter = ""

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.agentError {
                ErrorBanner(message: error) { store.dismissAgentError() }
            }
            HStack(spacing: 0) {
                agentList
                    // Finish or cancel the edit before switching agents.
                    .disabled(editorTarget != nil)
                    .opacity(editorTarget != nil ? 0.5 : 1)
                    .frame(width: 260)
                    .background(Theme.panel)
                Rectangle().fill(Theme.ridge).frame(width: 1)
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task { await store.loadAgents() }
        .onChange(of: store.agents.count > 6) { _, shown in
            if !shown { filter = "" }
        }
        .task(id: store.selectedAgentID) {
            guard let id = store.selectedAgentID else { return }
            await store.loadAgentRuntime(id)
        }
        .confirmationDialog(
            "Delete \(pendingDelete?.name ?? "this agent")?",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { if !$0 { pendingDelete = nil } }
            ),
            titleVisibility: .visible,
            presenting: pendingDelete
        ) { agent in
            Button("Delete Agent", role: .destructive) {
                Task { _ = await store.deleteAgent(agent.id) }
            }
        } message: { _ in
            Text("Its definition file and workspace folder are removed from disk. This can't be undone.")
        }
    }

    // MARK: List

    private var agentList: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                PageTitle(text: "Agents", count: store.agents.isEmpty ? nil : store.agents.count)
                Spacer()
                iconButton("arrow.clockwise", help: "Reload agents") {
                    Task { await store.loadAgents() }
                }
                iconButton("plus", help: "New agent") {
                    editorTarget = AgentEditorTarget(agent: nil)
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)

            if store.agents.count > 6 {
                TextField("Filter", text: $filter)
                    .textFieldStyle(.roundedBorder)
                    .padding(.horizontal, 12)
            }

            if store.agents.isEmpty && store.agentListLoading {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if store.agents.isEmpty {
                emptyList
            } else {
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(filteredAgents) { agent in
                            AgentListRow(agent: agent, selected: store.selectedAgentID == agent.id) {
                                store.openAgent(agent.id)
                            }
                            .overlay(alignment: .trailing) {
                                if agent.health.autoPaused {
                                    Button("Resume") { Task { await store.resumeAgent(agent.id) } }
                                        .controlSize(.mini)
                                        .disabled(store.resumingItemID != nil)
                                        .padding(.trailing, 8)
                                }
                            }
                            .contextMenu {
                                Button("Edit") {
                                    store.openAgent(agent.id)
                                    editorTarget = AgentEditorTarget(agent: agent)
                                }
                                .disabled(store.selectedAgentID != agent.id || store.agentRuntime == nil)
                                Button("Delete Agent…", role: .destructive) { pendingDelete = agent }
                            }
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.bottom, 12)
                }
            }
        }
    }

    private var filteredAgents: [AgentSummary] {
        let query = filter.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return store.agents }
        return store.agents.filter {
            $0.name.localizedCaseInsensitiveContains(query)
                || $0.description.localizedCaseInsensitiveContains(query)
        }
    }

    private var emptyList: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("No agents yet")
                .font(.system(size: Theme.body, weight: .medium))
            Text("Agents are teammates with their own instructions and tools. The main agent can hand them work.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.ash)
                .fixedSize(horizontal: false, vertical: true)
            Button("New Agent") { editorTarget = AgentEditorTarget(agent: nil) }
                .controlSize(.small)
        }
        .padding(16)
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private func iconButton(_ symbol: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: symbol) }
            .buttonStyle(.borderless)
            .hoverHint(help)
    }

    // MARK: Detail

    @ViewBuilder private var detail: some View {
        if let target = editorTarget {
            page(for: target.agent, editing: true)
                .id("edit-\(target.id)")
        } else if let agent = selectedAgent {
            page(for: agent, editing: false)
        } else if store.agentListLoading {
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Text(store.agents.isEmpty ? "Create an agent to get started." : "Select an agent to see its instructions, tools, and skills.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.ash)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func page(for agent: AgentSummary?, editing: Bool) -> some View {
        AgentDetailView(
            store: store,
            agent: agent,
            editing: editing,
            onEdit: { editorTarget = AgentEditorTarget(agent: agent) },
            onDone: { editorTarget = nil },
            onDelete: { if let agent { pendingDelete = agent } }
        )
    }

    private var selectedAgent: AgentSummary? {
        guard let id = store.selectedAgentID else { return nil }
        return store.agents.first(where: { $0.id == id })
    }

}

/// What the detail pane is editing: an existing agent, or nil for a new one.
private struct AgentEditorTarget: Identifiable {
    var id: String { agent?.id ?? "new" }
    let agent: AgentSummary?
}

private struct AgentListRow: View {
    let agent: AgentSummary
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                Text(agent.emoji)
                    .font(.system(size: Theme.body))
                    .frame(width: 22)
                VStack(alignment: .leading, spacing: 2) {
                    Text(agent.name)
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .lineLimit(1)
                    if agent.health.autoPaused {
                        PauseBadge(text: "Auto-paused: \(agent.health.consecutiveFailures) failures", tint: Theme.brick)
                    }
                    Text(agent.description.isEmpty ? "No description" : agent.description)
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.ash)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(
                selected ? Theme.ridge : hovering ? Theme.muted : .clear,
                in: RoundedRectangle(cornerRadius: 6)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .help(agent.health.autoPaused
            ? "Failing runs: \(agent.health.failingRunIds.joined(separator: ", "))"
            : agent.description)
    }
}

/// Right-hand chat with the main agent on the Agents screen. Same shape as
/// the Decisions panel: full window height, toggled from the toolbar.
struct MainAgentChatPanel: View {
    @Bindable var store: AppStore

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Main Agent").font(.system(size: 13, weight: .semibold))
                Spacer()
            }
            .padding(.horizontal, 16)
            .frame(height: RootView.titleBarHeight)
            .background(Theme.panel)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.ridge).frame(height: 1) }
            ChatView(store: store, compact: true)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
        }
        .background(Theme.panel)
    }
}

/// Title-bar toggle for the main-agent chat panel.
struct MainAgentChatToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.agentChatVisible.toggle()
        } label: {
            Image(systemName: "sidebar.right")
                .font(.system(size: 14))
                .foregroundStyle(Theme.ash)
        }
        .buttonStyle(.borderless)
        .help("Toggle Main Agent Chat (⌥⌘0)")
    }
}
