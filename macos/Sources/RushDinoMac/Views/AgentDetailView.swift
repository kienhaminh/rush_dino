import AppKit
import RushDinoCore
import SwiftUI

/// One agent page with two modes. Editing keeps the same layout and swaps
/// each value for its input in place. A nil agent is a new, unsaved one.
struct AgentDetailView: View {
    @Bindable var store: AppStore
    let agent: AgentSummary?
    let editing: Bool
    let onEdit: () -> Void
    let onDone: () -> Void
    let onDelete: () -> Void

    @State private var draft = AgentDraft()
    @State private var instructionsExpanded = false

    private var runtime: AgentRuntime? { store.agentRuntime }
    private var runtimeReady: Bool { runtime != nil && !store.agentDetailLoading }
    private var isNew: Bool { agent == nil }
    private var saving: Bool { store.agentCommandPending }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                header
                if editing || runtimeReady {
                    instructions
                    tools
                    skills
                } else {
                    ProgressView().controlSize(.small)
                }
                teamwork
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .pagePadding()
        }
        .onAppear {
            if editing {
                store.dismissAgentError()
                draft = AgentDraft(agent: agent, store: store)
            }
        }
        .onChange(of: agent?.id) { _, _ in instructionsExpanded = false }
    }

    // MARK: Header

    private var header: some View {
        HStack(alignment: .top, spacing: 14) {
            AgentAvatar(id: agent?.id ?? "", size: 48)

            VStack(alignment: .leading, spacing: 4) {
                if isNew {
                    TextField("Member name", text: $draft.name)
                        .textFieldStyle(.plain)
                        .font(.system(size: Theme.title, weight: .semibold))
                } else {
                    Text(agent?.name ?? "").font(.system(size: Theme.title, weight: .semibold))
                }
                if editing {
                    TextField("What this member helps with, in one sentence", text: $draft.description, axis: .vertical)
                        .textFieldStyle(.field)
                        .font(.system(size: Theme.secondary))
                        .lineLimit(1...3)
                } else {
                    Text(agent?.description.isEmpty == false ? agent!.description : "No description.")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    if let projects = agent?.projectAssignmentSummary {
                        Label(projects, systemImage: "folder")
                            .font(.system(size: Theme.micro))
                            .foregroundStyle(Theme.textSubtle)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                if isNew {
                    idLine
                } else {
                    Meta(text: agent?.id ?? "").textSelection(.enabled)
                }
            }
            Spacer(minLength: 12)
            if editing { editActions } else { viewActions }
        }
    }

    /// Live preview of the id a new agent gets, or why it can't be used.
    @ViewBuilder private var idLine: some View {
        let id = store.agentID(from: draft.name)
        if let problem = draft.idProblem(store: store) {
            Text(problem)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.danger)
        } else if id.isEmpty {
            Meta(text: "Pick a name. It becomes the agent's ID and can't be changed later.")
        } else {
            Meta(text: "ID: \(id). Can't be changed later.")
        }
    }

    private var viewActions: some View {
        HStack(spacing: 6) {
            Button("Edit", action: onEdit)
                .controlSize(.small)
                .disabled(!runtimeReady || saving)
                .help(runtimeReady ? "Edit this agent" : "Loading agent details…")
            Menu {
                Button("Show in Finder") { showInFinder() }
                    .disabled(agent?.workspace.isEmpty ?? true)
                Divider()
                Button("Delete Member…", role: .destructive, action: onDelete)
                    .disabled(agent?.teamRole == "pm")
            } label: {
                Image(systemName: "ellipsis")
            }
            .menuStyle(.button)
            .buttonStyle(.icon)
            .menuIndicator(.hidden)
            .fixedSize()
            .hoverHint("More actions")
            .disabled(saving)
        }
    }

    private var editActions: some View {
        HStack(spacing: 6) {
            Button("Cancel") {
                store.dismissAgentError()
                onDone()
            }
            .controlSize(.small)
            .keyboardShortcut(.cancelAction)
            .disabled(saving)
            Button {
                Task { await save() }
            } label: {
                if saving {
                    ProgressView().controlSize(.mini)
                } else {
                    Text(isNew ? "Add Member" : "Save")
                }
            }
            .buttonStyle(.primary)
            .controlSize(.small)
            .keyboardShortcut("s")
            .disabled(!draft.canSave(isNew: isNew, store: store) || saving)
            .help("Save (⌘S)")
        }
    }

    // MARK: Sections

    private var instructions: some View {
        let text = agent.map { agentInstructions(runtime, agentID: $0.id) } ?? ""
        let long = text.count > 700
        return AgentSection(title: "Instructions", trailing: editing ? "Markdown" : nil) {
            Group {
                if editing {
                    TextEditor(text: $draft.instructions)
                        .font(.system(size: Theme.secondary, design: .monospaced))
                        .scrollContentBackground(.hidden)
                        .frame(minHeight: 240)
                        .padding(-5)
                } else if text.isEmpty {
                    Text("No instructions yet. The agent works from its description.")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                } else {
                    VStack(alignment: .leading, spacing: 10) {
                        MarkdownText(source: text)
                            .frame(maxHeight: long && !instructionsExpanded ? 180 : nil, alignment: .top)
                            .clipped()
                        if long {
                            Button(instructionsExpanded ? "Show less" : "Show all") {
                                instructionsExpanded.toggle()
                            }
                            .buttonStyle(.textLink)
                            .font(.system(size: Theme.secondary))
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
            .card(fill: editing ? Theme.fill : .clear)
        }
    }

    @ViewBuilder private var tools: some View {
        if editing {
            AgentSection(title: "Tools", count: draft.tools.count, trailing: draft.tools.isEmpty ? "Choose at least one" : nil) {
                AgentChecklist(
                    items: draft.toolCatalog.map { ($0.name, $0.description) },
                    mono: true,
                    selection: $draft.tools
                )
            }
        } else {
            let items = runtime?.toolSections.flatMap(\.tools) ?? []
            AgentSection(title: "Tools", count: items.count) {
                if items.isEmpty {
                    emptyLine("No tools. Edit the agent to choose what it can use.")
                } else {
                    AgentRowCard {
                        ForEach(items, id: \.id) { tool in
                            AgentItemRow(name: tool.label, detail: tool.description, mono: true)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder private var skills: some View {
        if editing {
            AgentSection(title: "Skills", count: draft.skills.count) {
                if draft.skillCatalog.isEmpty {
                    emptyLine("No skills installed.")
                } else {
                    AgentChecklist(
                        items: draft.skillCatalog.map { ($0.name, $0.description) },
                        selection: $draft.skills
                    )
                }
            }
        } else {
            let items = runtime?.skills ?? []
            AgentSection(title: "Skills", count: items.count) {
                if items.isEmpty {
                    emptyLine("No skills. Edit the agent to attach installed skills.")
                } else {
                    AgentRowCard {
                        ForEach(items, id: \.name) { skill in
                            AgentItemRow(name: skill.name, detail: skill.description)
                        }
                    }
                }
            }
        }
    }

    private var teamwork: some View {
        let tags = commaList(agent?.claimTags)
        let inbox = agent?.inboxEnabled ?? false
        let projects = agent?.projectAssignments ?? []
        return AgentSection(title: "Herd connections") {
            AgentRowCard {
                if !projects.isEmpty {
                    teamworkRow("Assigned Projects") {
                        AgentChips(names: projects.map(\.projectName))
                    }
                }
                teamworkRow("Messages from other agents") {
                    if editing {
                        Toggle("Accept", isOn: $draft.inboxEnabled)
                            .toggleStyle(.tickBox)
                            .font(.system(size: Theme.secondary))
                    } else {
                        AgentStatus(text: inbox ? "Accepted" : "Ignored", active: inbox)
                    }
                }
                teamworkRow("Picks up work tagged") {
                    if editing {
                        TextField("Comma-separated, e.g. data, analytics", text: $draft.claimTags)
                            .textFieldStyle(.field)
                            .font(.system(size: Theme.secondary))
                    } else if tags.isEmpty {
                        emptyLine("No tags")
                    } else {
                        AgentChips(names: tags)
                    }
                }
                if agent?.dataCapable == true {
                    teamworkRow("Local files and data") {
                        AgentStatus(text: "Allowed", active: true)
                    }
                }
            }
        }
    }

    private func teamworkRow<Value: View>(_ label: String, @ViewBuilder value: () -> Value) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(label)
                .font(.system(size: Theme.secondary, weight: .medium))
                .frame(width: 200, alignment: .leading)
            value().frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }

    private func emptyLine(_ text: String) -> some View {
        Text(text)
            .font(.system(size: Theme.secondary))
            .foregroundStyle(Theme.textMuted)
    }

    // MARK: Actions

    private func save() async {
        if await store.saveAgentMetadata(draft.request(for: agent)) != nil {
            onDone()
        }
    }

    private func showInFinder() {
        guard let path = agent?.workspace, !path.isEmpty else { return }
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }
}

/// Checkbox grid with every option visible, in as many columns as fit.
private struct AgentChecklist: View {
    let items: [(name: String, detail: String)]
    var mono = false
    @Binding var selection: Set<String>

    var body: some View {
        LazyVGrid(
            columns: [GridItem(.adaptive(minimum: 260), spacing: 0, alignment: .topLeading)],
            alignment: .leading,
            spacing: 0
        ) {
            ForEach(items, id: \.name) { item in
                Toggle(isOn: Binding(
                    get: { selection.contains(item.name) },
                    set: { on in
                        if on { selection.insert(item.name) } else { selection.remove(item.name) }
                    }
                )) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.name)
                            .font(.system(size: Theme.secondary, design: mono ? .monospaced : .default))
                        if !item.detail.isEmpty {
                            Text(item.detail)
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textMuted)
                                .lineLimit(2)
                                .help(item.detail)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .toggleStyle(.tickBox)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
        }
        .padding(4)
        .card(fill: Theme.fill)
    }
}
