import RushDinoCore
import SwiftUI

/// Pinned records a render starts from instead of loading them from the server.
struct BrainPreview {
    var memory: BrainMemoryState?
    var selectedPath: String?
    var changes: [BrainChange] = []
}

/// Brain: what the bots know, read-only for the operator (docs/features/memory.md). Tabs: Memory,
/// Rules & Pins, Dreams and Skills. The operator corrects Brain by telling Main.
struct BrainView: View {
    @Bindable var store: AppStore
    @State private var memory: BrainMemoryState?
    @State private var selectedPath: String?
    @State private var loadingMemory = false
    @State private var error: String?
    @State private var changes: [BrainChange] = []

    init(store: AppStore, preview: BrainPreview? = nil) {
        self.store = store
        _memory = State(initialValue: preview?.memory)
        _changes = State(initialValue: preview?.changes ?? [])
        _selectedPath = State(initialValue: preview?.selectedPath)
    }

    private var files: [BrainMemoryFile] {
        guard let memory else { return [] }
        return [memory.memory] + memory.dailyFiles
    }

    private var selectedFile: BrainMemoryFile? {
        files.first { $0.path == selectedPath } ?? files.first
    }

    var body: some View {
        PageScaffold(store: store, title: Destination.brain.title) {
            BrainTabs(store: store)
        } content: {
            switch store.brainTab {
            case .memory:
                VStack(spacing: 0) {
                    if let error {
                        ErrorBanner(message: error) { self.error = nil }
                    }
                    if !changes.isEmpty {
                        RecentChanges(changes: changes, undo: undo)
                            .padding(EdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 16))
                        Rectangle().fill(Theme.hair).frame(height: 1)
                    }
                    memoryWorkspace
                }
                .task(id: store.api == nil) { await loadMemory() }
            case .pins:
                PinsView(store: store)
            case .dreams:
                DreamsView(store: store)
            case .skills:
                SkillsView(store: store)
            }
        }
    }

    // MARK: Memory

    private var memoryWorkspace: some View {
        HStack(spacing: 0) {
            fileList
                .frame(width: 236)
                .frame(maxHeight: .infinity, alignment: .top)
                .overlay(alignment: .trailing) { Rectangle().fill(Theme.hair).frame(width: 1) }
            memoryViewer
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var fileList: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 2) {
                if loadingMemory && memory == nil {
                    DinoLoader()
                } else if let memory {
                    SidebarLabel("Core")
                    fileRow(memory.memory)
                    SidebarLabel("Daily notes", count: memory.dailyFiles.count)
                    ForEach(memory.dailyFiles) { fileRow($0) }
                }
            }
            .padding(EdgeInsets(top: 4, leading: 8, bottom: 12, trailing: 8))
        }
        .scrollIndicators(.never)
    }

    private func fileRow(_ file: BrainMemoryFile) -> some View {
        let selected = file.path == selectedFile?.path
        return SidebarRow(selected: selected, height: 48) {
            selectedPath = file.path
        } label: {
            HStack(spacing: 10) {
                Image(systemName: file.isDaily ? "list.bullet" : "doc.text")
                    .font(.system(size: 13))
                    .foregroundStyle(selected ? Theme.text : Theme.icon)
                    .frame(width: 16)
                VStack(alignment: .leading, spacing: 1) {
                    Text(displayName(file))
                        .font(.ui(Theme.secondary, .medium))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                    Text("\(file.lineCount) lines · \(shortDate(file.updatedAt))")
                        .font(.ui(12))
                        .foregroundStyle(Theme.textSubtle)
                }
            }
        }
    }

    private func displayName(_ file: BrainMemoryFile) -> String {
        file.isDaily ? String(file.name.dropFirst("memory/daily/".count)) : file.name
    }

    private var memoryViewer: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let file = selectedFile {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 10) {
                        Text(displayName(file))
                            .font(.mono(15, .medium))
                            .lineLimit(1)
                        LabPill(text: file.isDaily ? "Daily note" : "Core memory")
                        Spacer()
                    }
                    .frame(minHeight: 28)
                    Text(file.isDaily
                        ? "Daily notes record recent events and decisions. The bots keep them; tell \(Mascot.name) to correct one."
                        : "Core memory stores what RushDino carries between conversations. The bots keep it; tell \(Mascot.name) to correct it.")
                        .font(.ui(Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .padding(.top, 6)
                    Text("\(file.lineCount) lines · \(byteSize(file.content)) · Updated \(longDate(file.updatedAt))")
                        .font(.ui(12))
                        .foregroundStyle(Theme.textSubtle)
                        .padding(.top, 2)
                }
                .padding(EdgeInsets(top: 16, leading: 28, bottom: 0, trailing: 28))
                MemoryEditor(text: .constant(file.content), isEditable: false, label: file.name)
                    .id(file.path)
            } else if loadingMemory {
                DinoLoader()
            } else {
                LabEmptyState(symbol: "doc.text", title: "No memory file", message: "Memory files will appear here when the server is ready.")
            }
        }
    }

    // MARK: Formatting

    private func shortDate(_ raw: String?) -> String {
        ServerDate.parse(raw).map(ServerDate.dayMonth) ?? "—"
    }

    private func longDate(_ raw: String?) -> String {
        guard let date = ServerDate.parse(raw) else { return "—" }
        return ServerDate.dayMonthYear(date) + ", " + ServerDate.time(date)
    }

    private func byteSize(_ text: String) -> String {
        let bytes = text.utf8.count
        return bytes >= 1024 ? String(format: "%.1f KB", Double(bytes) / 1024) : "\(bytes) B"
    }

    // MARK: Loading

    /// The operator's one write on Brain: undoing what a bot changed (docs/features/memory.md).
    private func undo(_ change: BrainChange, _ reason: UndoReason) async {
        guard let api = store.api else { return }
        do {
            try await api.undoBrainChange(id: change.id, reason: reason)
            error = nil
        } catch let failure as APIError where failure.statusCode == 409 {
            error = "That change was already undone."
        } catch {
            self.error = "The change could not be undone. \(error.localizedDescription)"
        }
        await loadMemory()
    }

    private func loadMemory() async {
        guard let api = store.api else { return }
        loadingMemory = true
        defer { loadingMemory = false }
        do {
            let response = try await api.getBrainMemory()
            memory = response
            if selectedPath == nil { selectedPath = response.memory.path }
            error = nil
        } catch {
            self.error = "Memory could not be loaded. \(error.localizedDescription)"
        }
        // A server without the changelog route leaves the feed out.
        changes = (try? await api.brainChanges(limit: 5)) ?? []
    }
}

/// Brain's tabs in the page header: the same pill tabs as Machine's.
private struct BrainTabs: View {
    @Bindable var store: AppStore

    var body: some View {
        OpsTabs(
            label: "Brain",
            selection: Binding(get: { store.brainTab }, set: { store.openBrain($0) }),
            options: BrainTab.allCases,
            title: \.title,
            height: RootView.headerControlHeight
        )
        .padding(.leading, 12)
    }
}

/// What the bots last added, edited or deleted in Brain; read-only.
struct RecentChanges: View {
    let changes: [BrainChange]
    var undo: ((BrainChange, UndoReason) async -> Void)?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text("Recent changes").font(.ui(Theme.secondary, .medium))
                Text("· the bots keep Brain up to date")
                    .font(.ui(12))
                    .foregroundStyle(Theme.textSubtle)
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            VStack(spacing: 0) {
                ForEach(changes) { RecentChangeRow(change: $0, undo: undo) }
            }
            .padding(4)
            .card()
        }
    }
}

private struct RecentChangeRow: View {
    let change: BrainChange
    let undo: ((BrainChange, UndoReason) async -> Void)?
    @State private var undoing = false

    var body: some View {
        HStack(spacing: 10) {
            Text(change.action.capitalized)
                .font(.ui(11.5, .medium))
                .foregroundStyle(tint)
                .frame(width: 58, alignment: .leading)
            AgentAvatar(id: change.actor, name: actorName, size: 18)
            Text(change.text ?? change.kind.capitalized)
                .font(.ui(Theme.secondary))
                .strikethrough(change.removes, color: Theme.textSubtle)
                .foregroundStyle(change.removes ? Theme.textSubtle : Theme.text)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(ServerDate.parse(change.at).map(ServerDate.time) ?? "")
                .font(.mono(12))
                .foregroundStyle(Theme.textSubtle)
            trailing
        }
        .padding(.horizontal, 10)
        .frame(height: 34)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private var trailing: some View {
        if change.undoneAt != nil {
            Text("Undone").font(.ui(12)).foregroundStyle(Theme.textSubtle)
        } else if change.undoable, let undo {
            Menu {
                ForEach(UndoReason.allCases, id: \.self) { reason in
                    Button(reason.title) {
                        undoing = true
                        Task {
                            await undo(change, reason)
                            undoing = false
                        }
                    }
                }
            } label: {
                Text("Undo").font(.ui(12, .medium))
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .buttonStyle(.ghost)
            .controlSize(.small)
            .fixedSize()
            .disabled(undoing)
            .accessibilityLabel("Undo this change")
        }
    }

    private var actorName: String { change.actor == "main" ? Mascot.name : "Dreamer" }

    private var tint: Color {
        switch change.action {
        case "added": Theme.success
        case "edited": Theme.accentText
        default: Theme.danger
        }
    }
}
