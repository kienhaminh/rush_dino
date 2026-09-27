import RushDinoCore
import SwiftUI

/// Experiments: a list on the left; the selected Experiment's Variants, run
/// panel and results on the right.
struct ExperimentsView: View {
    @Bindable var store: AppStore
    @State private var creating = false
    @State private var editing: EditingDraft?

    private var model: Experiments { store.experiments }

    var body: some View {
        VStack(spacing: 0) {
            if let error = model.error {
                ErrorBanner(message: error) { model.error = nil }
            }
            pageHeader
            HStack(spacing: 0) {
                list
                    .frame(width: 220)
                    .background(Theme.surface)
                Rectangle().fill(Theme.border).frame(width: 1)
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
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
    }

    private var pageHeader: some View {
        HStack(spacing: 12) {
            PageTitle(
                text: Destination.experiments.title,
                count: model.activeExperiments.isEmpty ? nil : model.activeExperiments.count
            )
            Spacer()
            Button { creating = true } label: { Image(systemName: "plus") }
                .buttonStyle(.icon)
                .hoverHint("New Experiment")
        }
        .pagePadding()
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }
    }

    @ViewBuilder private var detail: some View {
        if let view = model.view {
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    header(view)
                    VariantsSection(store: store, view: view) { editing = EditingDraft(draft: $0) }
                    RunPanel(store: store)
                    if let results = model.results, !results.inputs.isEmpty {
                        ExperimentResultsView(store: store, results: results)
                    }
                }
                .pagePadding()
            }
        } else if model.loading {
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Text("Create an Experiment to compare Variants side by side.")
                .foregroundStyle(Theme.textMuted)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var list: some View {
        List {
            ForEach(model.activeExperiments) { experiment in
                SidebarRow(
                    selected: model.selectedID == experiment.id,
                    height: experiment.description.isEmpty ? 28 : 40
                ) {
                    Task { if let api = store.api { await model.select(experiment.id, api: api) } }
                } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(experiment.name).lineLimit(1)
                        if !experiment.description.isEmpty {
                            Meta(text: experiment.description).lineLimit(1)
                        }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
    }

    private func header(_ view: ExperimentView) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(view.name).font(.system(size: Theme.headline, weight: .semibold))
                    Meta(text: "· \(view.activeVariants.count)")
                }
                if !view.description.isEmpty { Meta(text: view.description) }
            }
            Spacer()
            Button("Add Variant") {
                var draft = VariantDraft(name: "Variant \(view.variants.count + 1)")
                draft.profileId = model.options.defaultProfileID
                editing = EditingDraft(draft: draft)
            }
            Menu {
                Button("Archive Experiment", role: .destructive) {
                    Task { if let api = store.api { await model.archive(api: api) } }
                }
            } label: { Image(systemName: "ellipsis") }
                .menuStyle(.button)
                .buttonStyle(.icon)
                .menuIndicator(.hidden)
                .fixedSize()
        }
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
        VStack(alignment: .leading, spacing: 12) {
            Text("New Experiment").font(.headline)
            TextField("Name", text: $name)
            TextField("What it should show", text: $description)
            HStack {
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
        }
        .padding(20)
        .frame(width: 380)
    }
}

/// The Experiment's active Variants with their static prompt tokens.
private struct VariantsSection: View {
    let store: AppStore
    let view: ExperimentView
    let edit: (VariantDraft) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(text: "Variants")
            if view.activeVariants.isEmpty {
                Meta(text: "Add at least two Variants to compare.")
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
                ForEach(view.activeVariants) { variant in
                    card(variant)
                }
            }
        }
    }

    private func card(_ variant: VariantView) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(variant.name).font(.system(size: Theme.body, weight: .semibold)).lineLimit(1)
                Spacer()
                if variant.usedAt != nil { Meta(text: "used") }
            }
            Meta(text: "\(variant.spec.model.model) · \(variant.spec.skills.count) skills · \(variant.spec.tools.count) tools")
            Meta(text: "\(variant.tokens.total.formatted()) static prompt tokens")
            if let delta = store.experiments.saved[variant.id]?.deltaFromDefault {
                Text("\(TokenDelta.signed(delta.total)) vs the live default")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(delta.total > 0 ? Theme.attention : Theme.success)
            }
            HStack {
                Button(variant.usedAt == nil ? "Edit" : "Copy") { edit(VariantDraft(editing: variant)) }
                Button("Archive") {
                    Task { if let api = store.api { await store.experiments.archiveVariant(variant.id, api: api) } }
                }
            }
            .controlSize(.small)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.surface)
    }
}

enum TokenDelta {
    static func signed(_ value: Int) -> String {
        value > 0 ? "+\(value.formatted())" : value < 0 ? "−\((-value).formatted())" : "±0"
    }
}

/// Runs an input against every active Variant, with live progress, spend
/// against the experiment cap, and Stop.
private struct RunPanel: View {
    let store: AppStore
    @State private var input = ""
    @State private var projectID: String?
    @State private var repeats = 3
    @State private var pastTurns: [String] = []

    private var model: Experiments { store.experiments }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(text: "Run an input")
            TextEditor(text: $input)
                .font(.system(size: Theme.secondary))
                .frame(minHeight: 60, maxHeight: 120)
                .scrollContentBackground(.hidden)
                .padding(6)
                .fieldWell()
            HStack(spacing: 12) {
                Menu {
                    ForEach(pastTurns, id: \.self) { turn in
                        Button(String(turn.prefix(80))) { input = turn }
                    }
                } label: {
                    MenuKeyLabel(text: "From a desktop turn")
                }
                .keyMenu()
                .fixedSize()
                .disabled(pastTurns.isEmpty)
                HStack(spacing: 8) {
                    Text("Project").foregroundStyle(Theme.textMuted)
                    MenuPicker("Project", selection: $projectID, options: [nil] + store.projects.map { Optional($0.id) }) { id in
                        id.flatMap { id in store.projects.first { $0.id == id }?.name } ?? "Empty folder"
                    }
                    .frame(maxWidth: 220)
                }
                Stepper("Repeats: \(repeats)", value: $repeats, in: 1...10)
                    .fixedSize()
                Spacer()
                if model.isRunning {
                    Button("Stop", role: .destructive) {
                        Task { if let api = store.api { await model.stop(api: api) } }
                    }
                } else {
                    Button("Run") {
                        Task {
                            guard let api = store.api else { return }
                            await model.run(input: input, projectID: projectID, repeats: repeats, api: api)
                        }
                    }
                    .buttonStyle(.primary)
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        || (model.view?.activeVariants.isEmpty ?? true))
                }
            }
            if let refusal = model.refusal {
                Label(refusal.summary, systemImage: "externaldrive.badge.exclamationmark")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
            }
            if let running = model.running { progress(running) }
        }
        .task {
            guard let api = store.api else { return }
            let messages = (try? await api.getConversation(AppStore.defaultDesktopConversationID).messages) ?? []
            pastTurns = messages.filter { $0.role == .user }.map(\.content).reversed().prefix(20).map { $0 }
        }
    }

    private func progress(_ running: TrialsResponse) -> some View {
        let finished = running.trials.filter(\.status.isFinished).count
        return VStack(alignment: .leading, spacing: 6) {
            Meter(value: Double(finished) / Double(max(running.trials.count, 1)))
            HStack(spacing: 16) {
                Meta(text: "\(finished) of \(running.trials.count) Trials ended")
                ForEach(statusCounts(running), id: \.0) { Meta(text: "\($0.1) \($0.0.lowercased())") }
                Spacer()
                if let cap = model.experimentCap {
                    Meta(text: "Experiment spend today \(MetricsFormat.cost(cap.usedUsd))"
                        + (cap.capUsd.map { " of \(MetricsFormat.cost($0))" } ?? ""))
                        .foregroundStyle(cap.exceeded ? Theme.danger : Theme.textMuted)
                }
            }
            ForEach(running.trials.compactMap(\.workspaceRefusal), id: \.summary) { refusal in
                Meta(text: refusal.summary).foregroundStyle(Theme.danger)
            }
        }
    }

    private func statusCounts(_ running: TrialsResponse) -> [(String, Int)] {
        Dictionary(grouping: running.trials, by: \.status.label)
            .map { ($0.key, $0.value.count) }
            .sorted { $0.0 < $1.0 }
    }
}
