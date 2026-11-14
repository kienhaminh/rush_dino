import RushDinoCore
import SwiftUI

/// Pinned records a render starts from instead of loading them from the server.
struct BrainPreview {
    var memory: BrainMemoryState?
    var selectedPath: String?
}

struct BrainView: View {
    @Bindable var store: AppStore
    @State private var memory: BrainMemoryState?
    @State private var selectedPath: String?
    @State private var loadingMemory = false
    @State private var saving = false
    @State private var error: String?

    init(store: AppStore, preview: BrainPreview? = nil) {
        self.store = store
        _memory = State(initialValue: preview?.memory)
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
        PageScaffold(store: store, symbol: Destination.brain.symbol, title: Destination.brain.title) {
            VStack(spacing: 0) {
                if let error {
                    ErrorBanner(message: error) { self.error = nil }
                }
                memoryWorkspace
            }
        }
        .task { await loadMemory() }
    }

    // MARK: Memory

    private var memoryWorkspace: some View {
        HStack(spacing: 0) {
            fileRail
                .frame(width: 236)
                .frame(maxHeight: .infinity, alignment: .top)
                .overlay(alignment: .trailing) { Rectangle().fill(Theme.border).frame(width: 1) }
            memoryEditor
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var fileRail: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                if loadingMemory && memory == nil {
                    DinoLoader()
                } else if let memory {
                    railLabel("Core")
                    fileRow(memory.memory)
                    railLabel("Daily notes", count: memory.dailyFiles.count, addNote: true)
                    ForEach(memory.dailyFiles) { fileRow($0) }
                }
            }
            .padding(EdgeInsets(top: 4, leading: 10, bottom: 12, trailing: 10))
        }
        .scrollIndicators(.never)
    }

    private func railLabel(_ title: String, count: Int? = nil, addNote: Bool = false) -> some View {
        HStack(spacing: 6) {
            Text(title)
            if let count { Text("\(count)").fontWeight(.regular) }
            Spacer(minLength: 0)
            if addNote {
                Button {
                    Task { await createTodayNote() }
                } label: {
                    Image(systemName: "plus").font(.system(size: 11, weight: .medium))
                }
                .buttonStyle(.icon)
                .controlSize(.small)
                .hoverHint("New note for today")
                .disabled(saving || loadingMemory)
            }
        }
        .font(.system(size: 11.5, weight: .medium))
        .foregroundStyle(Theme.textSubtle)
        .frame(height: 24)
        .padding(.horizontal, 8)
        .padding(.top, title == "Core" ? 4 : 14)
        .padding(.bottom, 2)
    }

    private func fileRow(_ file: BrainMemoryFile) -> some View {
        let selected = file.path == selectedFile?.path
        return Button {
            selectedPath = file.path
        } label: {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: file.isDaily ? "list.bullet" : "doc.text")
                    .font(.system(size: 13))
                    .foregroundStyle(selected ? Theme.text : Theme.icon)
                    .frame(width: 16)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 0) {
                    Text(displayName(file))
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .lineLimit(1)
                    Text("\(file.lineCount) lines · \(shortDate(file.updatedAt))")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                }
                Spacer(minLength: 0)
                if store.brainDrafts[file.path] != nil {
                    Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
                        .padding(.top, 7)
                        .accessibilityLabel("Unsaved changes")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(selected ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 9))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func displayName(_ file: BrainMemoryFile) -> String {
        file.isDaily ? String(file.name.dropFirst("memory/daily/".count)) : file.name
    }

    private var memoryEditor: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let file = selectedFile {
                let dirty = store.brainDrafts[file.path] != nil
                let text = store.brainDrafts[file.path] ?? file.content
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 10) {
                        Text(displayName(file))
                            .font(.system(size: 17, weight: .semibold, design: .monospaced))
                            .lineLimit(1)
                        LabPill(text: file.isDaily ? "Daily note" : "Core memory")
                        Spacer()
                        if dirty {
                            HStack(spacing: 7) {
                                Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
                                Text("Unsaved changes")
                            }
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textSubtle)
                        }
                        Button("Save Changes") {
                            Task { await saveSelectedFile() }
                        }
                        .buttonStyle(.primary)
                        .disabled(saving || !dirty)
                    }
                    .frame(minHeight: 30)
                    Text(file.isDaily
                        ? "Daily notes record recent events and decisions."
                        : "Core memory stores information RushDino carries between conversations.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textMuted)
                        .padding(.top, 6)
                    Text("\(text.split(separator: "\n", omittingEmptySubsequences: false).count) lines · \(byteSize(text)) · Updated \(longDate(file.updatedAt))")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textSubtle)
                        .padding(.top, 2)
                }
                .padding(EdgeInsets(top: 14, leading: 28, bottom: 0, trailing: 28))
                MemoryEditor(
                    text: Binding(
                        get: { store.brainDrafts[file.path] ?? file.content },
                        set: { newValue in store.brainDrafts[file.path] = newValue == file.content ? nil : newValue }
                    ),
                    isEditable: !saving,
                    label: "Edit \(file.name)"
                )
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

    private func loadMemory(selecting name: String? = nil) async {
        guard let api = store.api else { return }
        loadingMemory = true
        defer { loadingMemory = false }
        do {
            let response = try await api.getBrainMemory()
            memory = response
            if let name, let file = ([response.memory] + response.dailyFiles).first(where: { $0.name == name }) {
                selectedPath = file.path
            } else if selectedPath == nil {
                selectedPath = response.memory.path
            }
            error = nil
        } catch {
            self.error = "Memory could not be loaded. \(error.localizedDescription)"
        }
    }

    private func saveSelectedFile() async {
        guard let api = store.api, let file = selectedFile,
              let content = store.brainDrafts[file.path] else { return }
        saving = true
        defer { saving = false }
        do {
            _ = try await api.saveBrainMemory(file, content: content)
            if store.brainDrafts[file.path] == content {
                store.brainDrafts[file.path] = nil
            }
            await loadMemory(selecting: file.name)
        } catch {
            self.error = "Memory could not be saved. \(error.localizedDescription)"
        }
    }

    private func createTodayNote() async {
        let date = ServerDate.utcDay(Date())
        let name = "memory/daily/\(date).md"
        if let file = files.first(where: { $0.name == name }) {
            selectedPath = file.path
            return
        }
        guard let api = store.api else { return }
        saving = true
        defer { saving = false }
        do {
            _ = try await api.createTodayBrainNote()
            await loadMemory(selecting: name)
        } catch {
            self.error = "Daily note could not be created. \(error.localizedDescription)"
        }
    }
}
