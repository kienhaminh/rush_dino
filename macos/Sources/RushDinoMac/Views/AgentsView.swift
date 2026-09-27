import RushDinoCore
import SwiftUI

struct AgentsView: View {
    @Bindable var store: AppStore
    @AppStorage(HerdViewMode.storageKey) private var viewMode: HerdViewMode = .list
    @State private var editorTarget: AgentEditorTarget?
    @State private var pendingDelete: AgentSummary?
    @State private var filter = ""
    @FocusState private var searchFocused: Bool
    @State private var showingMember = false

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
        VStack(alignment: .leading, spacing: 20) {
            header
            searchControls

            if store.agents.isEmpty && store.agentListLoading {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if store.agents.isEmpty {
                emptyHerd
            } else if filteredAgents.isEmpty {
                ContentUnavailableView.search(text: filter)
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
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                searchField.frame(minWidth: 200)
                HerdViewModePicker(selection: $viewMode)
            }
            VStack(alignment: .trailing, spacing: 12) {
                searchField
                HerdViewModePicker(selection: $viewMode)
            }
        }
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").foregroundStyle(Theme.textMuted)
            TextField("Find a member", text: $filter)
                .textFieldStyle(.plain)
                .focused($searchFocused)
                .foregroundStyle(Theme.text, Theme.textSubtle)
                .accessibilityLabel("Find a herd member")
            if !filter.isEmpty {
                Button { filter = "" } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain)
                    .help("Clear search")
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
                HerdMemberCard(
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
                .disabled(store.agentCommandPending)
        }
    }

    private func openMember(_ agent: AgentSummary) {
        store.openAgent(agent.id)
        showingMember = true
    }

    private var header: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .top, spacing: 16) {
                herdTitle
                Spacer(minLength: 16)
                herdActions
            }
            VStack(alignment: .leading, spacing: 16) {
                herdTitle
                herdActions
            }
        }
    }

    private var herdTitle: some View {
        VStack(alignment: .leading, spacing: 8) {
            PageTitle(text: "The Herd", count: store.agents.isEmpty ? nil : store.agents.count)
            Text("Your dinosaurs, working together.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
            if !store.agents.isEmpty {
                Text("\(store.agents.count) \(store.agents.count == 1 ? "member" : "members") · \(store.agents.filter { $0.health.autoPaused }.count) paused")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
            }
        }
    }

    private var herdActions: some View {
        HStack(spacing: 12) {
            Button { Task { await store.loadAgents() } } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.icon)
            .help("Reload herd")
            .disabled(store.agentListLoading)
            Button {
                editorTarget = AgentEditorTarget(agent: nil)
            } label: {
                Label("Add Member", systemImage: "plus")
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
        VStack(spacing: 0) {
            HStack {
                Button("Back to Herd", systemImage: "chevron.left") {
                    showingMember = false
                    store.dismissAgentError()
                }
                .buttonStyle(.ghost)
                .disabled(editorTarget != nil || store.agentCommandPending)
                Spacer()
            }
            .pagePadding([.horizontal, .top])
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
            .background(Theme.surface)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
            ChatView(store: store, compact: true)
                .environment(\.accentYielded, true)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
        }
        .background(Theme.surface)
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
                .foregroundStyle(Theme.textMuted)
        }
        .buttonStyle(.icon)
        .help("Toggle Main Agent Chat (⌥⌘0)")
    }
}
