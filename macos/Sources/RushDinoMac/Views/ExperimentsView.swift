import RushDinoCore
import SwiftUI

/// Experiments: a list on the left; the selected Experiment's Variants, run
/// panel and results on the right.
struct ExperimentsView: View {
    @Bindable var store: AppStore
    @State private var creating = false
    @State private var editing: EditingDraft?
    @State private var archiving = false

    private var model: Experiments { store.experiments }

    private var selectedName: String? {
        model.view?.name ?? model.activeExperiments.first { $0.id == model.selectedID }?.name
    }

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.experiments.symbol, title: Destination.experiments.title,
            subtitle: selectedName, subtitleIsName: true
        ) {
            VStack(spacing: 0) {
                if let error = model.error {
                    ErrorBanner(message: error) { model.error = nil }
                }
                HStack(spacing: 0) {
                    list
                    detail
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
            }
        }
        .task {
            guard let api = store.api else { return }
            async let list: Void = model.loadList(api: api)
            async let options: Void = model.loadOptions(api: api)
            _ = await (list, options)
        }
        .sheet(isPresented: $creating) {
            NewExperimentSheet(store: store)
        }
        .sheet(item: $editing) { item in
            VariantEditor(store: store, draft: item.draft)
        }
        .confirmationDialog("Archive this Experiment?", isPresented: $archiving, titleVisibility: .visible) {
            Button("Archive Experiment", role: .destructive) {
                Task { if let api = store.api { await model.archive(api: api) } }
            }
        } message: {
            Text("Its Variants and results stay in the history.")
        }
    }

    @ViewBuilder private var detail: some View {
        if let view = model.view {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    header(view)
                    LabSectionHeading(title: "Variants", detail: "\(view.activeVariants.count)", compact: true)
                    VariantsSection(store: store, view: view) { editing = EditingDraft(draft: $0) }
                    RunPanel(store: store)
                    ExperimentResultsView(store: store, results: model.results)
                }
                .padding(EdgeInsets(top: 8, leading: 26, bottom: 80, trailing: 28))
            }
        } else if model.loading {
            DinoLoader()
        } else if model.activeExperiments.isEmpty {
            LabEmptyState(
                symbol: "flask", title: "No experiments yet",
                message: "Create an Experiment to compare Variants side by side."
            ) {
                Button { creating = true } label: { Label("New experiment", systemImage: "plus") }
                    .buttonStyle(.primary)
            }
        }
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Experiments")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(Theme.textSubtle)
                Spacer()
                Button { creating = true } label: { Image(systemName: "plus").font(.system(size: 11, weight: .medium)) }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .hoverHint("New Experiment")
            }
            .padding(.leading, 8)
            .padding(.bottom, 6)
            ScrollView {
                VStack(spacing: 2) {
                    ForEach(model.activeExperiments) { experiment in
                        ExperimentRow(
                            experiment: experiment,
                            selected: model.selectedID == experiment.id,
                            summary: model.summaries[experiment.id],
                            running: model.selectedID == experiment.id ? model.running : nil
                        ) {
                            Task { if let api = store.api { await model.select(experiment.id, api: api) } }
                        }
                    }
                }
            }
            .scrollIndicators(.never)
        }
        .padding(EdgeInsets(top: 6, leading: 14, bottom: 12, trailing: 10))
        .frame(width: 212)
        .frame(maxHeight: .infinity, alignment: .top)
        .overlay(alignment: .trailing) { Rectangle().fill(Theme.border).frame(width: 1) }
    }

    private func header(_ view: ExperimentView) -> some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(view.name)
                    .font(.system(size: 22, weight: .semibold))
                    .tracking(-0.3)
                if !view.description.isEmpty {
                    Text(view.description)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                }
            }
            .layoutPriority(1)
            Spacer(minLength: 12)
            HStack(spacing: 4) {
                Button {
                    var draft = VariantDraft(name: "Variant \(view.variants.count + 1)")
                    draft.profileId = model.options.initialProfileID
                    editing = EditingDraft(draft: draft)
                } label: {
                    Label("Add variant", systemImage: "plus")
                }
                .buttonStyle(.labSoft)
                LabMoreMenu(hint: "Experiment actions") {
                    Button("Archive Experiment…", role: .destructive) { archiving = true }
                }
            }
            .fixedSize()
            .layoutPriority(2)
            .padding(.top, 2)
        }
    }
}

private struct ExperimentRow: View {
    let experiment: Experiment
    let selected: Bool
    let summary: Experiments.Summary?
    let running: TrialsResponse?
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 1) {
                Text(experiment.name)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .lineLimit(1)
                meta
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(
                selected ? Theme.selection : hovering ? Theme.hover : .clear,
                in: RoundedRectangle(cornerRadius: Theme.Radius.md)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    @ViewBuilder private var meta: some View {
        if let running, !running.finished {
            HStack(spacing: 6) {
                Circle().fill(Theme.accent).frame(width: 6, height: 6)
                Text("Running · \(running.trials.filter(\.status.isFinished).count) of \(running.trials.count)")
            }
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.textSubtle)
        } else if let summary {
            Text(counts(summary))
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
                .lineLimit(1)
        }
    }

    private func counts(_ summary: Experiments.Summary) -> String {
        var parts = ["\(summary.variants) \(summary.variants == 1 ? "variant" : "variants")"]
        if summary.inputs > 0 { parts.append("\(summary.inputs) \(summary.inputs == 1 ? "input" : "inputs")") }
        return parts.joined(separator: " · ")
    }
}

private struct EditingDraft: Identifiable {
    let id = UUID()
    let draft: VariantDraft
}

private struct NewExperimentSheet: View {
    let store: AppStore
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var description = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("New Experiment")
                .font(.system(size: 15, weight: .semibold))
            Text("Compare Variants of the agent’s configuration side by side on the same input.")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textMuted)
                .padding(.top, 6)
            TextField("Name", text: $name)
                .textFieldStyle(.field)
                .padding(.top, 16)
            TextField("What it should show", text: $description)
                .textFieldStyle(.field)
                .padding(.top, 10)
            HStack(spacing: 8) {
                Spacer()
                Button("Cancel") { dismiss() }
                Button("Create") {
                    Task {
                        guard let api = store.api else { return }
                        if await store.experiments.create(name: name, description: description, api: api) { dismiss() }
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            .padding(.top, 18)
        }
        .padding(20)
        .frame(width: 400)
    }
}

/// The Experiment's active Variants with their static prompt tokens.
private struct VariantsSection: View {
    let store: AppStore
    let view: ExperimentView
    let edit: (VariantDraft) -> Void
    @State private var showsTokens = false

    private var columns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 10, alignment: .top), count: max(1, min(view.activeVariants.count, 3)))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(view.activeVariants) { variant in
                    card(variant)
                }
            }
            if view.activeVariants.count < 2 {
                Text("Add at least two Variants to compare.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
            } else {
                LabDisclosure(title: "Prompt tokens", isOpen: $showsTokens)
            }
        }
    }

    private func card(_ variant: VariantView) -> some View {
        VariantCard(store: store, variant: variant, showsTokens: showsTokens, edit: edit)
    }
}

/// A Variant at a glance: its name and model. Configuration and prompt size live in the editor.
private struct VariantCard: View {
    let store: AppStore
    let variant: VariantView
    let showsTokens: Bool
    let edit: (VariantDraft) -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 6) {
            Button { edit(VariantDraft(editing: variant)) } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(variant.name)
                        .font(.system(size: Theme.secondary, weight: .semibold))
                        .lineLimit(1)
                    Text(variant.spec.model.model)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(1)
                    if showsTokens { tokens.padding(.top, 4) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .hoverHint(variant.usedAt == nil ? "Edit" : "Used: opens a copy")
            LabMoreMenu(hint: "Variant actions") {
                Button(variant.usedAt == nil ? "Edit" : "Copy") { edit(VariantDraft(editing: variant)) }
                Button("Archive", role: .destructive) {
                    Task { if let api = store.api { await store.experiments.archiveVariant(variant.id, api: api) } }
                }
            }
            .controlSize(.small)
            .opacity(hovering ? 1 : 0.55)
        }
        .padding(EdgeInsets(top: 9, leading: 12, bottom: 9, trailing: 6))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(hovering ? Theme.selection : Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .onHover { hovering = $0 }
    }

    private var tokens: some View {
        let spec = variant.spec
        return VStack(alignment: .leading, spacing: 1) {
            Text("\(variant.tokens.total.formatted()) static prompt tokens")
                .foregroundStyle(Theme.textMuted)
            if let delta = store.experiments.saved[variant.id]?.deltaFromDefault {
                Text("\(TokenDelta.signed(delta.total)) vs live default")
                    .foregroundStyle(delta.total > 0 ? Theme.attention : delta.total < 0 ? Theme.success : Theme.textSubtle)
            }
            Text("\(spec.skills.count) \(spec.skills.count == 1 ? "skill" : "skills"), \(spec.tools.count) \(spec.tools.count == 1 ? "tool" : "tools")")
                .foregroundStyle(Theme.textSubtle)
        }
        .font(.system(size: 11.5))
        .monospacedDigit()
        .lineLimit(1)
    }
}

enum TokenDelta {
    static func signed(_ value: Int) -> String {
        value > 0 ? "+\(value.formatted())" : value < 0 ? "−\((-value).formatted())" : "±0"
    }
}

/// Runs an input against every active Variant, with live progress and Stop.
private struct RunPanel: View {
    let store: AppStore
    @State private var input = ""
    @State private var projectID: String?
    @State private var repeats = 2
    @State private var pastTurns: [String] = []
    @State private var showsOptions = false
    @FocusState private var focused: Bool

    private var model: Experiments { store.experiments }

    private var variantCount: Int { model.view?.activeVariants.count ?? 0 }

    private var canRun: Bool {
        !input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && variantCount >= 2
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            LabSectionHeading(title: "Run an input")
            VStack(alignment: .leading, spacing: 0) {
                editor
                if let running = model.running, !running.finished {
                    progress(running)
                } else {
                    controls
                }
                if let refusal = model.refusal {
                    Label(refusal.summary, systemImage: "externaldrive.badge.exclamationmark")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.danger)
                        .padding(.top, 10)
                }
            }
            .padding(EdgeInsets(top: 12, leading: 16, bottom: 10, trailing: 12))
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay {
                RoundedRectangle(cornerRadius: 14)
                    .strokeBorder(focused ? Theme.accent.opacity(0.65) : Theme.borderStrong, lineWidth: focused ? 1.5 : 1)
            }
        }
        .task {
            guard let api = store.api else { return }
            let messages = (try? await api.getConversation(AppStore.defaultDesktopConversationID).messages) ?? []
            pastTurns = messages.filter { $0.role == .user }.map(\.content).reversed().prefix(20).map { $0 }
        }
    }

    private var trialCount: Int { variantCount * repeats }

    private var projectName: String {
        projectID.flatMap { id in store.projects.first { $0.id == id }?.name } ?? "Empty folder"
    }

    private var editor: some View {
        let running = model.running.flatMap { $0.finished ? nil : $0 }
        return ZStack(alignment: .topLeading) {
            if (running == nil ? input : running?.input.input ?? "").isEmpty {
                Text("Type the input every Variant should answer…")
                    .foregroundStyle(Theme.textSubtle)
                    .allowsHitTesting(false)
            }
            TextEditor(text: running == nil ? $input : .constant(running?.input.input ?? ""))
                .scrollContentBackground(.hidden)
                .scrollIndicators(.never)
                .focused($focused)
                .disabled(running != nil)
                .frame(minHeight: 40, maxHeight: 120)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.leading, -5)
                .padding(.top, -8)
        }
        .font(.system(size: 13.5))
        .lineSpacing(2)
        .padding(.top, 2)
    }

    private var controls: some View {
        HStack(spacing: 6) {
            LabMoreMenu(hint: "Use a recent desktop turn", symbol: "clock.arrow.circlepath") {
                ForEach(pastTurns, id: \.self) { turn in
                    Button(String(turn.prefix(80))) { input = turn }
                }
            }
            .disabled(pastTurns.isEmpty)
            Button { showsOptions.toggle() } label: {
                HStack(spacing: 5) {
                    Text("\(projectName), \(trialCount) \(trialCount == 1 ? "trial" : "trials")")
                    Image(systemName: "chevron.down").font(.system(size: 8.5, weight: .semibold))
                }
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.leading, 4)
            .hoverHint("Project and repeats")
            .popover(isPresented: $showsOptions, arrowEdge: .bottom) { options }
            Spacer(minLength: 8)
            Button {
                Task {
                    guard let api = store.api else { return }
                    await model.run(input: input, projectID: projectID, repeats: repeats, api: api)
                }
            } label: {
                Label("Run", systemImage: "play")
            }
            .buttonStyle(.primary)
            .keyboardShortcut(.return, modifiers: .command)
            .disabled(!canRun)
            .hoverHint(variantCount < 2 ? "Add two Variants first" : "Run (⌘↩)")
        }
        .padding(.top, 8)
        .padding(.leading, -6)
    }

    private var options: some View {
        Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 10) {
            GridRow {
                Text("Project").foregroundStyle(Theme.textMuted)
                LabSelect(title: projectName, maxWidth: 200) {
                    Button("Empty folder") { projectID = nil }
                    ForEach(store.projects) { project in
                        Button(project.name) { projectID = project.id }
                    }
                }
            }
            GridRow {
                Text("Repeats").foregroundStyle(Theme.textMuted)
                repeatsStepper
            }
        }
        .font(.system(size: 12))
        .padding(14)
    }

    private var repeatsStepper: some View {
        HStack(spacing: 2) {
            Button { repeats = max(1, repeats - 1) } label: { Image(systemName: "minus").font(.system(size: 10, weight: .medium)) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .disabled(repeats <= 1)
                .accessibilityLabel("Fewer repeats")
            Text("\(repeats)")
                .font(.system(size: 12, weight: .semibold))
                .monospacedDigit()
                .frame(minWidth: 16)
            Button { repeats = min(10, repeats + 1) } label: { Image(systemName: "plus").font(.system(size: 10, weight: .medium)) }
                .buttonStyle(.icon)
                .controlSize(.small)
                .disabled(repeats >= 10)
                .accessibilityLabel("More repeats")
        }
        .padding(.horizontal, 2)
        .frame(height: 28)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
    }

    private func progress(_ running: TrialsResponse) -> some View {
        let finished = running.trials.filter(\.status.isFinished).count
        return VStack(alignment: .leading, spacing: 0) {
            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    Capsule().fill(Theme.selection)
                    Capsule().fill(Theme.accent)
                        .frame(width: geometry.size.width * Double(finished) / Double(max(running.trials.count, 1)))
                }
            }
            .frame(height: 3)
            .padding(.top, 12)
            HStack(spacing: 12) {
                Text("\(finished) of \(running.trials.count) Trials ended")
                ForEach(statusCounts(running), id: \.0) { Text("\($0.1) \($0.0.lowercased())") }
                Spacer(minLength: 8)
                Button { Task { if let api = store.api { await model.stop(api: api) } } } label: {
                    Label("Stop", systemImage: "stop.fill")
                }
                .buttonStyle(.labLinkDestructive)
                .controlSize(.small)
            }
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.textSubtle)
            .padding(.top, 8)
            ForEach(running.trials.compactMap(\.workspaceRefusal), id: \.summary) { refusal in
                Text(refusal.summary)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.danger)
            }
        }
    }

    private func statusCounts(_ running: TrialsResponse) -> [(String, Int)] {
        Dictionary(grouping: running.trials, by: \.status.label)
            .map { ($0.key, $0.value.count) }
            .sorted { $0.0 < $1.0 }
    }
}
