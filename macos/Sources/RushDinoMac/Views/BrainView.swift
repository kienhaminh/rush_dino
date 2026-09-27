import RushDinoCore
import SwiftUI

enum BrainSection: String, CaseIterable {
    case memory = "Memory"
    case graph = "Knowledge Graph"
}

struct BrainView: View {
    @Bindable var store: AppStore
    @Binding var section: BrainSection
    @State private var memory: BrainMemoryState?
    @State private var selectedPath: String?
    @State private var facts: [BrainFact] = []
    @State private var selectedFactID: String?
    @State private var factQuery = ""
    @State private var loadingMemory = false
    @State private var loadingFacts = false
    @State private var graphEnabled = true
    @State private var saving = false
    @State private var error: String?
    @State private var pendingDelete: BrainFact?

    private var files: [BrainMemoryFile] {
        guard let memory else { return [] }
        return [memory.memory] + memory.dailyFiles
    }

    private var selectedFile: BrainMemoryFile? {
        files.first { $0.path == selectedPath } ?? files.first
    }

    private var selectedFact: BrainFact? {
        facts.first { $0.id == selectedFactID } ?? facts.first
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PageTitle(text: Destination.brain.title)
                .padding(.bottom, 12)

            if let error {
                HStack(spacing: 10) {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(Theme.danger)
                    Text(error)
                        .font(.system(size: Theme.secondary))
                    Spacer()
                    Button("Dismiss") { self.error = nil }
                        .buttonStyle(.ghost)
                }
                .padding(12)
                .card(fill: Theme.dangerSurface)
                .padding(.bottom, 12)
            }

            Group {
                switch section {
                case .memory: memoryWorkspace
                case .graph: graphWorkspace
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).stroke(Theme.border))
        }
        .pagePadding()
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await loadMemory() }
        .task(id: factQuery) {
            guard section == .graph else { return }
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
            await loadFacts()
        }
        .onChange(of: section) { _, newSection in
            if newSection == .graph { Task { await loadFacts() } }
        }
        .confirmationDialog(
            "Forget this fact?",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { if !$0 { pendingDelete = nil } }
            ),
            presenting: pendingDelete
        ) { fact in
            Button("Forget Fact", role: .destructive) {
                Task { await deleteFact(fact) }
            }
        } message: { _ in
            Text("This removes the fact and its evidence from the knowledge graph.")
        }
    }

    private var memoryWorkspace: some View {
        GeometryReader { geometry in
            HStack(spacing: 0) {
                fileRail
                    .frame(width: geometry.size.width < 720 ? 190 : 250)
                Rectangle().fill(Theme.border).frame(width: 1)
                memoryEditor
                    .frame(maxWidth: .infinity)
                if geometry.size.width >= 920 {
                    Rectangle().fill(Theme.border).frame(width: 1)
                    fileDetails
                        .frame(width: 220)
                }
            }
        }
    }

    private var fileRail: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Memory Files")
                    .font(.system(size: Theme.secondary, weight: .semibold))
                Spacer()
                Button {
                    Task { await createTodayNote() }
                } label: {
                    Image(systemName: "plus")
                }
                .buttonStyle(.icon)
                .hoverHint("New note for today")
                .disabled(saving || loadingMemory)
            }
            .padding(.horizontal, 14)
            .frame(height: 46)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

            if loadingMemory && memory == nil {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(files) { file in
                            Button {
                                selectedPath = file.path
                            } label: {
                                HStack(alignment: .top, spacing: 10) {
                                    Image(systemName: file.isDaily ? "note.text" : "doc.text")
                                        .font(.system(size: 14))
                                        .foregroundStyle(file.path == selectedFile?.path ? Theme.accent : Theme.textMuted)
                                        .frame(width: 18)
                                    VStack(alignment: .leading, spacing: 3) {
                                        HStack(spacing: 5) {
                                            Text(file.isDaily ? String(file.name.dropFirst("memory/daily/".count)) : file.name)
                                                .font(.system(size: Theme.secondary, weight: .medium))
                                                .lineLimit(1)
                                            if store.brainDrafts[file.path] != nil {
                                                Circle().fill(Theme.attentionFill).frame(width: 5, height: 5)
                                            }
                                        }
                                        Text(file.isDaily ? "Daily note" : "Core memory")
                                            .font(.system(size: Theme.micro))
                                            .foregroundStyle(Theme.textMuted)
                                    }
                                    Spacer(minLength: 0)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 10)
                                .background(file.path == selectedFile?.path ? Theme.accentSurface : .clear,
                                            in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(6)
                }
            }
        }
    }

    private var memoryEditor: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Text(selectedFile?.name ?? "Memory")
                    .font(.system(size: Theme.secondary, weight: .semibold, design: .monospaced))
                    .lineLimit(1)
                Spacer()
                if let file = selectedFile, store.brainDrafts[file.path] != nil {
                    Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
                    Text("Unsaved changes")
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.textMuted)
                }
                Button("Save Changes") {
                    Task { await saveSelectedFile() }
                }
                .font(.system(size: Theme.secondary, weight: .semibold))
                .buttonStyle(.primary)
                .disabled(selectedFile == nil || saving || selectedFile.map { store.brainDrafts[$0.path] == nil } == true)
            }
            .padding(.horizontal, 18)
            .frame(height: 46)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

            if let file = selectedFile {
                TextEditor(text: Binding(
                    get: { store.brainDrafts[file.path] ?? file.content },
                    set: { newValue in
                        store.brainDrafts[file.path] = newValue == file.content ? nil : newValue
                    }
                ))
                .font(.system(size: 13, design: .monospaced))
                .foregroundStyle(Theme.text)
                .scrollContentBackground(.hidden)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .accessibilityLabel("Edit \(file.name)")
                .disabled(saving)
            } else {
                ContentUnavailableView("No memory file", systemImage: "doc.text",
                                       description: Text("Memory files will appear here when the server is ready."))
            }
        }
    }

    private var fileDetails: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("File Details")
                .font(.system(size: Theme.secondary, weight: .semibold))
            if let file = selectedFile {
                detailRow("Name", file.name)
                detailRow("Lines", "\(file.lineCount)")
                detailRow("Size", ByteCountFormatter.string(fromByteCount: Int64(file.sizeBytes), countStyle: .file))
                detailRow("Updated", formattedDate(file.updatedAt))
                Rectangle().fill(Theme.border).frame(height: 1)
                Text(file.isDaily ? "Daily notes record recent events and decisions." : "Core memory stores information RushDino carries between conversations.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var graphWorkspace: some View {
        GeometryReader { geometry in
            HStack(spacing: 0) {
                factRail
                    .frame(width: geometry.size.width < 780 ? 280 : 350)
                Rectangle().fill(Theme.border).frame(width: 1)
                factDetails
                    .frame(maxWidth: .infinity)
            }
        }
    }

    private var factRail: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").foregroundStyle(Theme.textMuted)
                TextField("Search facts", text: $factQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: Theme.secondary))
                if !factQuery.isEmpty {
                    Button { factQuery = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain)
                        .hoverHint("Clear")
                        .foregroundStyle(Theme.textMuted)
                }
            }
            .padding(.horizontal, 12)
            .frame(height: 46)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
            if loadingFacts && facts.isEmpty {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if !graphEnabled {
                VStack(spacing: 12) {
                    Image(systemName: "point.3.connected.trianglepath.dotted")
                        .font(.system(size: 26))
                        .foregroundStyle(Theme.textMuted)
                    Text("Knowledge Graph is off")
                        .font(.system(size: Theme.secondary, weight: .semibold))
                    Text("Turn it on to capture facts from conversations.")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .multilineTextAlignment(.center)
                    Button("Enable Knowledge Graph") {
                        Task { await enableGraph() }
                    }
                    .buttonStyle(.primary)
                }
                .padding(20)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if facts.isEmpty {
                ContentUnavailableView("No facts found", systemImage: "point.3.connected.trianglepath.dotted",
                                       description: Text("Facts extracted from conversations will appear here."))
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(facts) { fact in
                            Button {
                                selectedFactID = fact.id
                            } label: {
                                VStack(alignment: .leading, spacing: 5) {
                                    Text(fact.subject)
                                        .font(.system(size: Theme.secondary, weight: .medium))
                                        .lineLimit(1)
                                    Text("\(fact.predicate.replacingOccurrences(of: "_", with: " "))  ·  \(fact.object)")
                                        .font(.system(size: Theme.secondary))
                                        .foregroundStyle(Theme.textMuted)
                                        .lineLimit(2)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 14)
                                .padding(.vertical, 11)
                                .background(fact.id == selectedFact?.id ? Theme.accentSurface : .clear)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            Rectangle().fill(Theme.border).frame(height: 1)
                        }
                    }
                }
            }
        }
    }

    private var factDetails: some View {
        VStack(alignment: .leading, spacing: 20) {
            HStack {
                Text("Fact Details")
                    .font(.system(size: Theme.secondary, weight: .semibold))
                Spacer()
                if let selectedFact {
                    Button("Forget Fact", role: .destructive) { pendingDelete = selectedFact }
                        .font(.system(size: Theme.secondary))
                        .buttonStyle(.ghost)
                        .foregroundStyle(Theme.danger)
                }
            }
            .frame(height: 46)
            .padding(.horizontal, 18)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

            if let fact = selectedFact {
                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(fact.subject)
                                .font(.system(size: 22, weight: .semibold))
                            HStack(spacing: 8) {
                                Text(fact.predicate.replacingOccurrences(of: "_", with: " "))
                                    .foregroundStyle(Theme.accentText)
                                Image(systemName: "arrow.right")
                                    .foregroundStyle(Theme.textMuted)
                                Text(fact.object)
                            }
                            .font(.system(size: 16))
                            .textSelection(.enabled)
                        }
                        Rectangle().fill(Theme.border).frame(height: 1)
                        HStack(spacing: 30) {
                            detailColumn("Confidence", "\(Int((fact.confidence * 100).rounded()))%")
                            detailColumn("Sources", "\(fact.supportCount)")
                            detailColumn("Last seen", formattedDate(fact.lastSeenAt))
                        }
                        VStack(alignment: .leading, spacing: 12) {
                            Text("Evidence")
                                .font(.system(size: Theme.secondary, weight: .semibold))
                            if fact.evidence.isEmpty {
                                Text("No evidence snippet available.")
                                    .foregroundStyle(Theme.textMuted)
                            } else {
                                ForEach(Array(fact.evidence.enumerated()), id: \.offset) { _, snippet in
                                    Text(snippet)
                                        .font(.system(size: Theme.secondary))
                                        .textSelection(.enabled)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        .padding(12)
                                        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                                }
                            }
                        }
                    }
                    .padding(22)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                ContentUnavailableView("Select a fact", systemImage: "point.3.connected.trianglepath.dotted")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private func detailRow(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label).font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
            Text(value).font(.system(size: Theme.secondary)).textSelection(.enabled)
        }
    }

    private func detailColumn(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
            Text(value).font(.system(size: Theme.secondary, weight: .medium))
        }
    }

    private func formattedDate(_ raw: String?) -> String {
        guard let raw else { return "—" }
        let date = Self.fractionalDates.date(from: raw) ?? Self.wholeDates.date(from: raw)
        guard let date else { return "—" }
        return date.formatted(date: .abbreviated, time: .shortened)
    }

    private static let wholeDates = ISO8601DateFormatter()
    private static let fractionalDates: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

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
        let date = Date().formatted(.iso8601.year().month().day().dateSeparator(.dash))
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

    private func loadFacts() async {
        guard let api = store.api else { return }
        loadingFacts = true
        defer { loadingFacts = false }
        do {
            let config = try await api.getJSON("/api/config")
            graphEnabled = config["knowledge_graph"]?["enabled"]?.boolValue ?? false
            if !graphEnabled {
                facts = []
                selectedFactID = nil
                error = nil
                return
            }
            let response = try await api.getBrainFacts(query: factQuery)
            guard !Task.isCancelled else { return }
            facts = response.items
            if !facts.contains(where: { $0.id == selectedFactID }) {
                selectedFactID = facts.first?.id
            }
            error = nil
        } catch {
            guard !Task.isCancelled else { return }
            facts = []
            selectedFactID = nil
            self.error = "Knowledge Graph could not be loaded. Check the connection and retry."
        }
    }

    private func enableGraph() async {
        guard let api = store.api else { return }
        loadingFacts = true
        do {
            try await api.setBrainGraphEnabled(true)
            graphEnabled = true
            await loadFacts()
        } catch {
            self.error = "Knowledge Graph could not be enabled. \(error.localizedDescription)"
        }
        loadingFacts = false
    }

    private func deleteFact(_ fact: BrainFact) async {
        guard let api = store.api else { return }
        do {
            try await api.deleteBrainFact(fact.id)
            await loadFacts()
        } catch {
            self.error = "Fact could not be removed. \(error.localizedDescription)"
        }
    }
}
