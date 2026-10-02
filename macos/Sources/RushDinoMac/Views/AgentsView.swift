import RushDinoCore
import SwiftUI

struct AgentsView: View {
    @Bindable var store: AppStore
    @AppStorage(HerdViewMode.storageKey) private var viewMode: HerdViewMode = .grid
    @State private var editorTarget: AgentEditorTarget?
    @State private var pendingDelete: AgentSummary?
    @State private var filter = ""
    @FocusState private var searchFocused: Bool
    @State private var showingMember = false
    @Environment(\.workspaceContentWidth) private var contentWidth

    private var compact: Bool { contentWidth < 620 }

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.agentError {
                ErrorBanner(message: error) { store.dismissAgentError() }
            }
            if showingMember || editorTarget != nil {
                memberPage
            } else {
                herd
            }
        }
        .task { await store.loadAgents() }
        .task(id: store.selectedAgentID) {
            guard let id = store.selectedAgentID else { return }
            await store.loadAgentRuntime(id)
        }
        .confirmationDialog(
            "Delete \(pendingDelete?.name ?? "this member")?",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { if !$0 { pendingDelete = nil } }
            ),
            titleVisibility: .visible,
            presenting: pendingDelete
        ) { agent in
            Button("Delete Member", role: .destructive) {
                Task {
                    if await store.deleteAgent(agent.id) {
                        showingMember = false
                        editorTarget = nil
                    }
                }
            }
        } message: { _ in
            Text("Its definition file and workspace folder are removed from disk. This can't be undone.")
        }
    }

    private var herd: some View {
        PagePanel(alignment: .leading, spacing: 12) {
            toolbar

        } content: {
            if store.agents.isEmpty && store.agentListLoading {
                DinoLoader()
            } else if store.agents.isEmpty {
                emptyHerd
            } else if filteredAgents.isEmpty {
                AppUnavailableView("No members found", icon: .search, description: Text("No members match “\(filter)”."))
            } else {
                ScrollView {
                    if viewMode == .grid {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 16)], spacing: 16) {
                            ForEach(filteredAgents) { agent in
                                member(agent)
                            }
                        }
                    } else {
                        LazyVStack(spacing: 0) {
                            ForEach(filteredAgents) { agent in
                                member(agent)
                                Rectangle().fill(Theme.border).frame(height: 1)
                            }
                        }
                    }
                }
            }
        }
        .pagePadding()
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var searchControls: some View {
        searchField.frame(maxWidth: compact ? .infinity : 240)
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            AppIcon(.search).foregroundStyle(Theme.textMuted)
            TextField("Find a member", text: $filter)
                .textFieldStyle(.plain)
                .focused($searchFocused)
                .foregroundStyle(Theme.text, Theme.textSubtle)
                .accessibilityLabel("Find a herd member")
            if !filter.isEmpty {
                Button { filter = "" } label: { AppIcon(.xCircle) }
                    .buttonStyle(.plain)
                    .help("Clear search")
                    .accessibilityLabel("Clear member search")
            }
        }
        .font(.system(size: Theme.secondary))
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .fieldWell(focused: searchFocused)
    }

    private func member(_ agent: AgentSummary) -> some View {
        Group {
            if viewMode == .grid {
                AgentGridCard(
                    agent: agent,
                    resuming: store.resumingItemID != nil,
                    open: { openMember(agent) },
                    resume: { Task { await store.resumeAgent(agent.id) } }
                )
            } else {
                HerdMemberRow(
                    agent: agent,
                    resuming: store.resumingItemID != nil,
                    open: { openMember(agent) },
                    resume: { Task { await store.resumeAgent(agent.id) } }
                )
            }
        }
        .contextMenu {
            Button("Open Member") { openMember(agent) }
            Button("Delete Member…", role: .destructive) { pendingDelete = agent }
                .disabled(store.agentCommandPending || agent.teamRole == "pm")
        }
    }

    private func openMember(_ agent: AgentSummary) {
        store.openAgent(agent.id)
        showingMember = true
    }

    private var toolbar: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) {
                Text("\(store.agents.count) teammates")
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
                Spacer(minLength: 8)
                searchControls
                herdActions
            }
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Text("\(store.agents.count) teammates")
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .foregroundStyle(Theme.textMuted)
                    Spacer(minLength: 8)
                    herdActions
                }
                HStack(spacing: 10) {
                    searchControls
                    Spacer(minLength: 0)
                }
            }
        }
    }

    private var herdActions: some View {
        HStack(spacing: 12) {
            HerdViewModePicker(selection: $viewMode)
            Button { Task { await store.loadAgents() } } label: {
                AppIcon(.refresh)
            }
            .buttonStyle(.icon)
            .help("Reload herd")
            .accessibilityLabel("Reload herd")
            .disabled(store.agentListLoading)
            Button {
                editorTarget = AgentEditorTarget(agent: nil)
            } label: {
                Label("Add Member", icon: .plus)
            }
            .buttonStyle(.primary)
        }
        .fixedSize()
    }

    private var filteredAgents: [AgentSummary] {
        let query = filter.trimmingCharacters(in: .whitespacesAndNewlines)
        return store.agents.filter {
            query.isEmpty || $0.name.localizedCaseInsensitiveContains(query)
                || $0.description.localizedCaseInsensitiveContains(query)
        }.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    private var emptyHerd: some View {
        VStack(spacing: 12) {
            DinoAvatar(size: 64)
            Text("Your herd starts here")
                .font(.system(size: Theme.headline, weight: .semibold))
            Text("Add a member with its own instructions, tools, and skills.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var memberPage: some View {
        PagePanel {
            HStack {
                Button("Back to Herd", icon: .chevL) {
                    showingMember = false
                    store.dismissAgentError()
                }
                .buttonStyle(.ghost)
                .disabled(editorTarget != nil || store.agentCommandPending)
                Spacer()
            }
            .pagePadding([.horizontal, .top])
        } content: {
            if let target = editorTarget {
                page(for: target.agent, editing: true).id("edit-\(target.id)")
            } else if let agent = selectedAgent {
                page(for: agent, editing: false)
            } else {
                Text("This member is no longer in the herd.")
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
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
        store.agents.first { $0.id == store.selectedAgentID }
    }
}

private struct AgentEditorTarget: Identifiable {
    var id: String { agent?.id ?? "new" }
    let agent: AgentSummary?
}
