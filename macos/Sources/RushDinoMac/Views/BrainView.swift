import RushDinoCore
import SwiftUI

enum BrainSection: String, CaseIterable {
    case memory = "Memory"
    case graph = "Knowledge Graph"
}

/// Pinned records a render starts from instead of loading them from the server.
struct BrainPreview {
    var memory: BrainMemoryState?
    var facts: [BrainFact] = []
    var section: BrainSection = .memory
    var selectedPath: String?
    var selectedFactID: String?
    var selectedEntity: String?
    var showsDetails = false
}

struct BrainView: View {
    @Bindable var store: AppStore
    @State private var section: BrainSection
    @State private var memory: BrainMemoryState?
    @State private var selectedPath: String?
    @State private var facts: [BrainFact]
    @State private var allFacts: [BrainFact]
    @State private var layout: BrainGraphLayout
    @State private var viewport = BrainGraphViewport()
    @State private var selectedFactID: String?
    @State private var selectedEntity: String?
    @State private var hubTab: HubTab
    @State private var hubOpen = true
    @State private var confirmingForget = false
    @State private var factQuery = ""
    @State private var loadingMemory = false
    @State private var loadingFacts = false
    @State private var graphEnabled = true
    @State private var saving = false
    @State private var error: String?

    private enum HubTab { case facts, details }

    init(store: AppStore, preview: BrainPreview? = nil) {
        self.store = store
        _section = State(initialValue: preview?.section ?? .memory)
        _memory = State(initialValue: preview?.memory)
        _selectedPath = State(initialValue: preview?.selectedPath)
        _facts = State(initialValue: preview?.facts ?? [])
        _allFacts = State(initialValue: preview?.facts ?? [])
        _layout = State(initialValue: BrainGraphLayout.make(facts: preview?.facts ?? []))
        _selectedFactID = State(initialValue: preview?.selectedFactID)
        _selectedEntity = State(initialValue: preview?.selectedEntity)
        _hubTab = State(initialValue: preview?.showsDetails == true ? .details : .facts)
    }

    private var files: [BrainMemoryFile] {
        guard let memory else { return [] }
        return [memory.memory] + memory.dailyFiles
    }

    private var selectedFile: BrainMemoryFile? {
        files.first { $0.path == selectedPath } ?? files.first
    }

    private var selectedFact: BrainFact? {
        allFacts.first { $0.id == selectedFactID } ?? facts.first { $0.id == selectedFactID }
    }

    /// Facts the search keeps, narrowed to the selected entity.
    private var listedFacts: [BrainFact] {
        guard let entity = selectedEntity else { return facts }
        return facts.filter { $0.subject == entity || $0.object == entity }
    }

    private var matched: Set<String>? {
        factQuery.trimmingCharacters(in: .whitespaces).isEmpty ? nil : Set(facts.map(\.id))
    }

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.brain.symbol, title: Destination.brain.title,
            leading: { tabs }
        ) {
            VStack(spacing: 0) {
                if let error {
                    ErrorBanner(message: error) { self.error = nil }
                }
                switch section {
                case .memory: memoryWorkspace
                case .graph: graphWorkspace
                }
            }
        }
        .task { await loadMemory() }
        .task { if allFacts.isEmpty { await loadFacts() } }
        .task(id: factQuery) {
            guard section == .graph else { return }
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
            await loadFacts()
        }
        .onChange(of: section) { _, newSection in
            if newSection == .graph { Task { await loadFacts() } }
        }
        .onChange(of: allFacts.map(\.id)) {
            layout = BrainGraphLayout.make(facts: allFacts)
            viewport = BrainGraphViewport()
        }
    }

    // MARK: Tabs

    private var tabs: some View {
        HStack(spacing: 2) {
            tab(.memory, count: files.isEmpty ? nil : files.count)
            tab(.graph, count: allFacts.isEmpty ? nil : allFacts.count)
        }
        .padding(.leading, 6)
    }

    private func tab(_ value: BrainSection, count: Int?) -> some View {
        Button {
            section = value
        } label: {
            HStack(spacing: 6) {
                Text(value.rawValue)
                if let count {
                    Text("\(count)").fontWeight(.regular).foregroundStyle(Theme.textSubtle).monospacedDigit()
                }
            }
            .font(.system(size: 12.5, weight: .medium))
            .foregroundStyle(section == value ? Theme.text : Theme.textSubtle)
            .padding(.horizontal, 10)
            .frame(height: RootView.headerControlHeight)
            .background(section == value ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 7))
            .contentShape(RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(section == value ? .isSelected : [])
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

    // MARK: Knowledge graph

    private var graphWorkspace: some View {
        ZStack(alignment: .topLeading) {
            Theme.canvas
            if !graphEnabled {
                graphOff
            } else if loadingFacts && allFacts.isEmpty {
                DinoLoader()
            } else if allFacts.isEmpty {
                LabEmptyState(
                    symbol: "point.3.connected.trianglepath.dotted", title: "No facts found",
                    message: "Facts extracted from conversations will appear here."
                )
            } else {
                BrainGraphCanvas(
                    layout: layout, facts: allFacts, selectedFactID: selectedFactID, selectedEntity: selectedEntity,
                    matched: matched, reserved: EdgeInsets(top: 72, leading: 32, bottom: 72, trailing: 384),
                    viewport: $viewport, pickFact: pickFact, pickEntity: pickEntity
                )
            }
            if graphEnabled {
                searchField
                    .padding(.leading, 16)
                    .padding(.top, 12)
                hub
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
                    .padding(.trailing, 16)
                    .padding(.top, 12)
                if !allFacts.isEmpty {
                    graphControls
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                        .padding(16)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .clipped()
    }

    private var graphOff: some View {
        LabEmptyState(
            symbol: "point.3.connected.trianglepath.dotted", title: "Knowledge Graph is off",
            message: "Turn it on to capture facts from conversations."
        ) {
            Button("Enable Knowledge Graph") { Task { await enableGraph() } }
                .buttonStyle(.primary)
        }
    }

    private func floating<Content: View>(radius: CGFloat, @ViewBuilder content: () -> Content) -> some View {
        content()
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius).strokeBorder(Theme.border))
            .shadow(color: .black.opacity(0.07), radius: 14, y: 4)
    }

    private var searchField: some View {
        floating(radius: 14) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.icon)
                TextField("Search \(allFacts.count) facts", text: $factQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: Theme.secondary))
                if !factQuery.isEmpty {
                    Text("\(facts.count) of \(allFacts.count)")
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textSubtle)
                    Button { factQuery = "" } label: { Image(systemName: "xmark").font(.system(size: 10, weight: .medium)) }
                        .buttonStyle(.icon)
                        .controlSize(.small)
                        .hoverHint("Clear")
                }
            }
            .padding(.leading, 14)
            .padding(.trailing, 8)
            .frame(width: 296, height: 40)
        }
    }

    private var graphControls: some View {
        HStack(spacing: 10) {
            floating(radius: 15) {
                HStack(spacing: 0) {
                    zoomButton("minus", help: "Zoom out") { viewport.zoom = max(viewport.zoom / 1.2, BrainGraphViewport.zoomRange.lowerBound) }
                    Text(BrainGraphCanvas.percent(viewport))
                        .font(.system(size: 12))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textMuted)
                        .frame(minWidth: 40)
                    zoomButton("plus", help: "Zoom in") { viewport.zoom = min(viewport.zoom * 1.2, BrainGraphViewport.zoomRange.upperBound) }
                    zoomButton("arrow.up.left.and.arrow.down.right", help: "Fit to view") { viewport = BrainGraphViewport() }
                }
                .padding(.horizontal, 3)
                .frame(height: 30)
            }
            HStack(spacing: 14) {
                legend("Confident", color: Theme.textSubtle.opacity(0.7))
                legend("Low confidence", color: Theme.attentionFill)
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.textSubtle)
        }
    }

    private func zoomButton(_ symbol: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 11, weight: .medium)).frame(width: 26, height: 26)
        }
        .buttonStyle(.icon)
        .controlSize(.small)
        .hoverHint(help)
        .accessibilityLabel(help)
    }

    private func legend(_ title: String, color: Color) -> some View {
        HStack(spacing: 6) {
            Rectangle().fill(color).frame(width: 18, height: 1.5)
            Text(title)
        }
    }

    // MARK: Facts popup

    private var hub: some View {
        floating(radius: hubOpen ? 18 : 23) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 2) {
                    hubTabButton(.facts, title: "Facts", count: allFacts.count)
                    hubTabButton(.details, title: "Details", count: nil)
                    Spacer()
                    Button { hubOpen.toggle() } label: {
                        Image(systemName: hubOpen ? "chevron.down" : "chevron.up").font(.system(size: 11, weight: .medium))
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.icon)
                    .accessibilityLabel(hubOpen ? "Collapse" : "Expand")
                }
                .padding(.horizontal, 8)
                .frame(height: 46)
                if hubOpen {
                    ScrollView {
                        Group {
                            switch hubTab {
                            case .facts: factsTab
                            case .details: detailsTab
                            }
                        }
                        .padding(EdgeInsets(top: 4, leading: 16, bottom: 16, trailing: 16))
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .scrollIndicators(.never)
                    .frame(maxHeight: 468)
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(width: 336)
        }
    }

    private func hubTabButton(_ value: HubTab, title: String, count: Int?) -> some View {
        Button {
            hubTab = value
            hubOpen = true
        } label: {
            HStack(spacing: 6) {
                Text(title)
                if let count { Text("\(count)").fontWeight(.regular).foregroundStyle(Theme.textSubtle).monospacedDigit() }
            }
            .font(.system(size: 12.5, weight: .medium))
            .foregroundStyle(hubOpen && hubTab == value ? Theme.text : Theme.textSubtle)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(hubOpen && hubTab == value ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 7))
            .contentShape(RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
    }

    private var factsTab: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("What agents have learned about you from working with you. Derived from conversations, so it can be stale or wrong.")
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
                .padding(.bottom, 10)
            if let entity = selectedEntity {
                HStack(spacing: 10) {
                    HStack(spacing: 4) {
                        Text(BrainGraphLayout.label(entity)).lineLimit(1)
                        Button { selectedEntity = nil } label: { Image(systemName: "xmark").font(.system(size: 9, weight: .semibold)) }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Clear filter")
                    }
                    .font(.system(size: 11.5, weight: .medium))
                    .padding(.horizontal, 8)
                    .frame(height: 20)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 6))
                    Text("\(listedFacts.count) \(listedFacts.count == 1 ? "fact" : "facts")")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                }
                .padding(.bottom, 8)
            }
            if listedFacts.isEmpty {
                VStack(spacing: 4) {
                    Text("No facts found").font(.system(size: Theme.secondary, weight: .semibold)).foregroundStyle(Theme.textMuted)
                    Text("Facts extracted from conversations will appear here.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textSubtle)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 40)
            } else {
                VStack(spacing: 0) {
                    ForEach(listedFacts) { factRow($0) }
                }
                .padding(.horizontal, -10)
            }
        }
    }

    private func factRow(_ fact: BrainFact) -> some View {
        let low = fact.confidence < brainLowConfidence
        return Button {
            pickFact(fact.id)
        } label: {
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(fact.subject)
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text("\(Int((fact.confidence * 100).rounded()))%")
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .foregroundStyle(low ? Theme.attention : Theme.textSubtle)
                }
                Text("\(Text(predicate(fact)).foregroundStyle(Theme.accentText)) → \(fact.object)")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(fact.id == selectedFactID ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 10))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(fact.id == selectedFactID ? .isSelected : [])
    }

    @ViewBuilder private var detailsTab: some View {
        if let fact = selectedFact {
            let low = fact.confidence < brainLowConfidence
            VStack(alignment: .leading, spacing: 0) {
                if low {
                    HStack(alignment: .top, spacing: 9) {
                        Image(systemName: "hand.raised").font(.system(size: 12)).foregroundStyle(Theme.attentionFill).padding(.top, 2)
                        Text("Low confidence · last seen \(shortDate(fact.lastSeenAt)). Check the evidence before relying on it.")
                            .font(.system(size: 12.5))
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
                    .padding(.bottom, 14)
                }
                Text(fact.subject)
                    .font(.system(size: 17, weight: .semibold))
                    .textSelection(.enabled)
                HStack(spacing: 6) {
                    Text(predicate(fact)).foregroundStyle(Theme.accentText)
                    Text("→").foregroundStyle(Theme.textSubtle)
                    Text(fact.object)
                }
                .font(.system(size: Theme.secondary))
                .textSelection(.enabled)
                .padding(.top, 6)
                HStack(alignment: .top, spacing: 20) {
                    statColumn("Confidence", "\(Int((fact.confidence * 100).rounded()))%") {
                        GeometryReader { geometry in
                            ZStack(alignment: .leading) {
                                Capsule().fill(Theme.selection)
                                Capsule().fill(low ? Theme.attentionFill : Theme.accent)
                                    .frame(width: geometry.size.width * min(max(fact.confidence, 0), 1))
                            }
                        }
                        .frame(width: 76, height: 3)
                    }
                    statColumn("Sources", "\(fact.supportCount)") { EmptyView() }
                    statColumn("Last seen", longDate(fact.lastSeenAt)) { EmptyView() }
                }
                .padding(.top, 18)
                .padding(.bottom, 20)
                Text("Evidence")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.bottom, 4)
                if fact.evidence.isEmpty {
                    Text("No evidence snippet available.")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textMuted)
                } else {
                    ForEach(Array(fact.evidence.enumerated()), id: \.offset) { _, snippet in
                        HStack(alignment: .top, spacing: 8) {
                            Image(systemName: "bubble.left").font(.system(size: 11)).foregroundStyle(Theme.icon).padding(.top, 2)
                            Text(snippet).textSelection(.enabled)
                        }
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textMuted)
                        .padding(.vertical, 4)
                    }
                }
                forgetControls(fact)
            }
        } else {
            VStack(spacing: 4) {
                Text("Select a fact").font(.system(size: Theme.secondary, weight: .semibold)).foregroundStyle(Theme.textMuted)
                Text("Pick an edge in the graph or a row in Facts.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 72)
        }
    }

    private func statColumn<Extra: View>(_ label: String, _ value: String, @ViewBuilder extra: () -> Extra) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
            Text(value)
                .font(.system(size: Theme.secondary, weight: .semibold))
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize()
                .padding(.top, 1)
                .padding(.bottom, 6)
            extra()
        }
    }

    @ViewBuilder private func forgetControls(_ fact: BrainFact) -> some View {
        if confirmingForget {
            VStack(alignment: .leading, spacing: 0) {
                Text("Forget this fact?").font(.system(size: Theme.secondary, weight: .semibold))
                Text("This removes the fact and its evidence from the knowledge graph.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
                HStack(spacing: 8) {
                    Spacer()
                    Button("Cancel") { confirmingForget = false }.buttonStyle(.ghost)
                    Button("Forget Fact") {
                        confirmingForget = false
                        Task { await deleteFact(fact) }
                    }
                    .buttonStyle(.secondary)
                    .foregroundStyle(Theme.danger)
                }
                .padding(.top, 10)
            }
            .padding(EdgeInsets(top: 12, leading: 14, bottom: 10, trailing: 12))
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: 12))
            .padding(.top, 18)
        } else {
            HStack {
                Spacer()
                Button("Forget Fact", role: .destructive) { confirmingForget = true }
                    .buttonStyle(.secondary)
            }
            .padding(.top, 18)
        }
    }

    // MARK: Selection

    private func pickFact(_ id: String) {
        selectedFactID = id
        selectedEntity = nil
        hubTab = .details
        hubOpen = true
        confirmingForget = false
    }

    private func pickEntity(_ entity: String) {
        selectedEntity = selectedEntity == entity ? nil : entity
        selectedFactID = nil
        hubTab = .facts
        hubOpen = true
        confirmingForget = false
    }

    // MARK: Formatting

    private func predicate(_ fact: BrainFact) -> String {
        fact.predicate.replacingOccurrences(of: "_", with: " ")
    }

    private func date(_ raw: String?) -> Date? {
        guard let raw else { return nil }
        return Self.fractionalDates.date(from: raw) ?? Self.wholeDates.date(from: raw)
    }

    private func shortDate(_ raw: String?) -> String {
        date(raw).map { $0.formatted(.dateTime.day().month(.abbreviated)) } ?? "—"
    }

    private func longDate(_ raw: String?) -> String {
        guard let date = date(raw) else { return "—" }
        return date.formatted(.dateTime.day().month(.abbreviated).year()) + ", " + date.formatted(date: .omitted, time: .shortened)
    }

    private func byteSize(_ text: String) -> String {
        let bytes = text.utf8.count
        return bytes >= 1024 ? String(format: "%.1f KB", Double(bytes) / 1024) : "\(bytes) B"
    }

    private static let wholeDates = ISO8601DateFormatter()
    private static let fractionalDates: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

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
                allFacts = []
                selectedFactID = nil
                error = nil
                return
            }
            let response = try await api.getBrainFacts(query: factQuery)
            guard !Task.isCancelled else { return }
            facts = response.items
            if factQuery.isEmpty {
                allFacts = response.items
            } else if allFacts.isEmpty {
                allFacts = try await api.getBrainFacts(query: "").items
            }
            if let id = selectedFactID, !allFacts.contains(where: { $0.id == id }) {
                selectedFactID = nil
            }
            if selectedFactID == nil && selectedEntity == nil { selectedFactID = allFacts.first?.id }
            error = nil
        } catch {
            guard !Task.isCancelled else { return }
            facts = []
            allFacts = []
            selectedFactID = nil
            if section == .graph { self.error = "Knowledge Graph could not be loaded. Check the connection and retry." }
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
            selectedFactID = nil
            await loadFacts()
        } catch {
            self.error = "Fact could not be removed. \(error.localizedDescription)"
        }
    }
}
