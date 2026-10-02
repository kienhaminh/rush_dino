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
    @State private var graphPanelOpen = true
    @State private var showingFactDetails = false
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
            if let error {
                HStack(spacing: 10) {
                    AppIcon(.warning, size: 16)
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
            if geometry.size.width < 750 {
                VStack(spacing: 0) {
                    fileRail
                        .frame(maxWidth: .infinity)
                        .frame(height: min(220, max(150, geometry.size.height * 0.32)))
                    Rectangle().fill(Theme.border).frame(height: 1)
                    memoryEditor
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else {
                HStack(spacing: 0) {
                    fileRail
                        .frame(width: geometry.size.width < 920 ? 250 : 280)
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
    }

    private var fileRail: some View {
        PagePanel {
            HStack {
                Text("Memory Files")
                    .font(.system(size: Theme.secondary, weight: .semibold))
                Spacer()
                Button {
                    Task { await createTodayNote() }
                } label: {
                    AppIcon(.plus, size: 16)
                }
                .buttonStyle(.icon)
                .hoverHint("New note for today")
                .accessibilityLabel("New note for today")
                .disabled(saving || loadingMemory)
            }
            .padding(.horizontal, 14)
            .frame(height: 46)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

        } content: {
            if loadingMemory && memory == nil {
                DinoLoader()
            } else {
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(files) { file in
                            Button {
                                selectedPath = file.path
                            } label: {
                                HStack(alignment: .top, spacing: 10) {
                                    AppIcon(file.isDaily ? .memory : .doc, size: 14)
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
        PagePanel {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    editorFileTitle
                    Spacer(minLength: 4)
                    unsavedStatus
                    saveChangesButton
                }
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 10) {
                        editorFileTitle
                        Spacer(minLength: 4)
                        saveChangesButton
                    }
                    unsavedStatus
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

        } content: {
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
                AppUnavailableView("No memory file", icon: .doc,
                                   description: Text("Memory files will appear here when the server is ready."))
            }
        }
    }

    private var editorFileTitle: some View {
        Text(selectedFile?.name ?? "Memory")
            .font(.system(size: Theme.secondary, weight: .semibold, design: .monospaced))
            .lineLimit(1)
            .truncationMode(.middle)
    }

    @ViewBuilder private var unsavedStatus: some View {
        if let file = selectedFile, store.brainDrafts[file.path] != nil {
            Label { Text("Unsaved changes") } icon: { AppIcon(.dot, size: Theme.micro) }
                .labelStyle(.titleAndIcon)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
        }
    }

    private var saveChangesButton: some View {
        Button("Save Changes") {
            Task { await saveSelectedFile() }
        }
        .font(.system(size: Theme.secondary, weight: .semibold))
        .buttonStyle(.primary)
        .disabled(selectedFile == nil || saving || selectedFile.map { store.brainDrafts[$0.path] == nil } == true)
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
            knowledgeGraphCanvas
                .overlay(alignment: .topTrailing) {
                    VStack(spacing: 0) {
                        HStack(spacing: 4) {
                            graphPanelTab("Facts", details: false)
                            graphPanelTab("Details", details: true)
                            Spacer(minLength: 4)
                            Button { graphPanelOpen.toggle() } label: {
                                AppIcon(graphPanelOpen ? .chevU : .chevD, size: 16)
                            }
                            .buttonStyle(.icon)
                            .accessibilityLabel(graphPanelOpen ? "Collapse facts panel" : "Expand facts panel")
                        }
                        .padding(8)
                        if graphPanelOpen {
                            Divider()
                            Group {
                                if showingFactDetails { factDetails } else { factRail }
                            }
                            .frame(maxHeight: .infinity, alignment: .top)
                            .frame(height: max(180, min(420, geometry.size.height - 120)), alignment: .top)
                        }
                    }
                    .frame(width: min(360, max(240, geometry.size.width - 28)))
                    .background(Theme.surface, in: RoundedRectangle(cornerRadius: 16))
                    .overlay { RoundedRectangle(cornerRadius: 16).strokeBorder(Theme.border) }
                    .padding(14)
                }
        }
    }

    private func graphPanelTab(_ title: String, details: Bool) -> some View {
        Button {
            showingFactDetails = details
            graphPanelOpen = true
        } label: {
            Text(title)
                .font(.system(size: Theme.secondary, weight: .medium))
                .padding(.horizontal, 12)
                .frame(height: 30)
                .background(showingFactDetails == details ? Theme.fill : .clear, in: Capsule())
        }
        .buttonStyle(.plain)
    }

    private var knowledgeGraphCanvas: some View {
        ZStack {
            KnowledgeGraphView(facts: facts, selectedFactID: selectedFact?.id) {
                selectedFactID = $0
                showingFactDetails = true
                graphPanelOpen = true
            }
            if !graphEnabled {
                VStack(spacing: 8) {
                    AppIcon(.plans, size: 26)
                        .foregroundStyle(Theme.textMuted)
                    Text("Knowledge Graph is off")
                        .font(.system(size: Theme.secondary, weight: .semibold))
                    Button("Enable Knowledge Graph") { Task { await enableGraph() } }
                        .buttonStyle(.primary)
                }
                .padding(18)
                .card(fill: Theme.surface)
            } else if facts.isEmpty && !loadingFacts {
                AppUnavailableView("No facts found", icon: .plans,
                                   description: Text("Facts extracted from conversations will appear here."))
            } else if loadingFacts && facts.isEmpty {
                DinoLoader()
            }
        }
        .background(Theme.canvas)
        .overlay(alignment: .bottomTrailing) {
            HStack(spacing: 12) {
                Label { Text("Confident") } icon: { AppIcon(.dot, size: Theme.micro) }
                Label { Text("Low confidence") } icon: { AppIcon(.dot, size: Theme.micro) }
                    .foregroundStyle(Theme.attention)
            }
            .font(.system(size: Theme.micro))
            .padding(10)
            .background(Theme.surface.opacity(0.92), in: Capsule())
            .padding(12)
        }
    }

    private var factRail: some View {
        PagePanel {
            HStack(spacing: 8) {
                AppIcon(.search, size: 16).foregroundStyle(Theme.textMuted)
                TextField("Search facts", text: $factQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: Theme.secondary))
                if !factQuery.isEmpty {
                    Button { factQuery = "" } label: { AppIcon(.xCircle, size: 16) }
                        .buttonStyle(.plain)
                        .hoverHint("Clear")
                        .foregroundStyle(Theme.textMuted)
                        .accessibilityLabel("Clear fact search")
                }
            }
            .padding(.horizontal, 12)
            .frame(height: 46)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
        } content: {
            if loadingFacts && facts.isEmpty {
                DinoLoader()
            } else if facts.isEmpty {
                AppUnavailableView("No facts found", icon: .plans,
                                   description: Text("Facts extracted from conversations will appear here."))
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(facts) { fact in
                            Button {
                                selectedFactID = fact.id
                                showingFactDetails = true
                            } label: {
                                VStack(alignment: .leading, spacing: 5) {
                                    Text(fact.subject)
                                        .font(.system(size: Theme.secondary, weight: .medium))
                                        .lineLimit(1)
                                    Text("\(fact.predicate.replacingOccurrences(of: "_", with: " "))  ·  \(fact.object)")
                                        .font(.system(size: Theme.secondary))
                                        .foregroundStyle(Theme.textMuted)
                                        .lineLimit(2)
                                    HStack(spacing: 7) {
                                        Text("\(Int((fact.confidence * 100).rounded()))% confidence")
                                        Text("·")
                                        Text("\(fact.supportCount) \(fact.supportCount == 1 ? "source" : "sources")")
                                    }
                                    .font(.system(size: Theme.micro))
                                    .foregroundStyle(fact.confidence < 0.55 ? Theme.attention : Theme.textMuted)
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
        PagePanel(alignment: .leading, spacing: 20) {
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

        } content: {
            if let fact = selectedFact {
                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(fact.subject)
                                .font(.system(size: 22, weight: .semibold))
                            HStack(spacing: 8) {
                                Text(fact.predicate.replacingOccurrences(of: "_", with: " "))
                                    .foregroundStyle(Theme.accentText)
                                AppIcon(.arrowR, size: 16)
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
                AppUnavailableView("Select a fact", icon: .plans)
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
