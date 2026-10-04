import RushDinoCore
import SwiftUI

struct AgentsView: View {
    @Bindable var store: AppStore
    @AppStorage(HerdViewMode.storageKey) private var viewMode: HerdViewMode = .grid
    @State private var editorTarget: AgentEditorTarget?
    @State private var pendingDelete: AgentSummary?
    @State private var showingMember = false

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.agents.symbol, title: Destination.agents.title,
            subtitle: memberCrumb, subtitleIsName: true
        ) {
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

    private var memberCrumb: String? {
        guard showingMember || editorTarget != nil else { return nil }
        guard let target = editorTarget else { return selectedAgent?.name }
        return target.agent?.name ?? "New member"
    }

    private var herd: some View {
        VStack(alignment: .leading, spacing: 0) {
            bar
            if store.agents.isEmpty && store.agentListLoading {
                DinoLoader()
            } else if store.agents.isEmpty {
                emptyHerd
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        if !projectManagers.isEmpty { group("Project PMs", projectManagers) }
                        if !team.isEmpty { group("Team", team) }
                    }
                    .padding(.bottom, 4)
                }
                .scrollIndicators(.never)
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, 4)
        .padding(.bottom, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var bar: some View {
        HStack(spacing: 10) {
            Text(summaryLine)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textSubtle)
            Spacer(minLength: 12)
            HerdViewModePicker(selection: $viewMode)
            Button { Task { await store.loadAgents() } } label: {
                Image(systemName: "arrow.clockwise").font(.system(size: 12))
            }
            .buttonStyle(.icon)
            .help("Refresh")
            .accessibilityLabel("Refresh")
            .disabled(store.agentListLoading)
            Button {
                editorTarget = AgentEditorTarget(agent: nil)
            } label: {
                Label("New Agent", systemImage: "plus")
            }
            .buttonStyle(.primary)
        }
        .padding(.top, 2)
        .padding(.bottom, 16)
    }

    private func group(_ title: String, _ agents: [AgentSummary]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(title).fontWeight(.semibold).foregroundStyle(Theme.textMuted)
                Text("\(agents.count)").foregroundStyle(Theme.textSubtle)
            }
            .font(.system(size: 12))
            .accessibilityAddTraits(.isHeader)
            if viewMode == .grid {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 250), spacing: 12)], spacing: 12) {
                    ForEach(agents) { member($0) }
                }
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(agents) { agent in
                        member(agent)
                        if agent.id != agents.last?.id { Rectangle().fill(Theme.border).frame(height: 1) }
                    }
                }
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
                .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
            }
        }
        .padding(.top, 2)
        .padding(.bottom, 20)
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
                .disabled(store.agentCommandPending || agent.teamRole == "pm")
        }
    }

    private func openMember(_ agent: AgentSummary) {
        store.openAgent(agent.id)
        showingMember = true
    }

    private var projectManagers: [AgentSummary] { sorted.filter { $0.teamRole == "pm" } }

    private var team: [AgentSummary] { sorted.filter { $0.teamRole != "pm" } }

    private var sorted: [AgentSummary] {
        store.agents.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    private var summaryLine: String {
        var parts: [String] = []
        let pms = projectManagers.count
        if pms > 0 { parts.append("\(pms) Project \(pms == 1 ? "PM" : "PMs")") }
        let others = team.count
        if others > 0 || pms == 0 { parts.append("\(others) \(others == 1 ? "teammate" : "teammates")") }
        let paused = store.agents.filter { $0.health.autoPaused }.count
        if paused > 0 { parts.append("\(paused) paused") }
        return parts.joined(separator: " · ")
    }

    private var emptyHerd: some View {
        VStack(spacing: 12) {
            MascotAvatar(size: 72)
            Text("Your team starts here")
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
                Button("Back to Agents", systemImage: "chevron.left") {
                    showingMember = false
                    store.dismissAgentError()
                }
                .buttonStyle(.ghost)
                .disabled(editorTarget != nil || store.agentCommandPending)
                Spacer()
            }
            .padding(.horizontal, 24)
            .padding(.top, 4)
            if let target = editorTarget {
                page(for: target.agent, editing: true).id("edit-\(target.id)")
            } else if let agent = selectedAgent {
                page(for: agent, editing: false)
            } else {
                Text("This member is no longer on the team.")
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
