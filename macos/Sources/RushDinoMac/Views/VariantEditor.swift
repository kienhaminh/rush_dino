import RushDinoCore
import SwiftUI

/// Builds a Variant against the live configuration: model, prompt layers,
/// skills, tools and compaction. Saving shows the static token delta.
struct VariantEditor: View {
    let store: AppStore
    @State var draft: VariantDraft
    @Environment(\.dismiss) private var dismiss
    @State private var agentPrompt = ""
    @State private var userPreferences = ""
    @State private var openLayers: Set<Layer> = []
    @State private var lastSaved: VariantSaved?
    @State private var saving = false

    private enum Layer: Hashable { case agent, user }

    private var options: Experiments.Options { store.experiments.options }

    var body: some View {
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                Text(draft.replacing == nil ? "New Variant" : "Edit Variant")
                    .font(.system(size: 15, weight: .semibold))
                Text("Built against the live configuration; whatever you leave untouched stays the same as the live default.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(EdgeInsets(top: 20, leading: 24, bottom: 4, trailing: 24))
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    variantGroup
                    promptLayers
                    skills
                    tools
                    compaction
                    if let lastSaved { savedTokens(lastSaved) }
                }
                .padding(.horizontal, 24)
                .padding(.bottom, 8)
            }
            footer
        }
        .frame(width: 560, height: 680)
        .onAppear {
            agentPrompt = draft.agentPrompt ?? options.agentPrompt ?? ""
            userPreferences = draft.userPreferences ?? options.userPreferences ?? ""
        }
    }

    private var models: [String] {
        guard let profile = draft.profileId ?? options.initialProfileID else { return [] }
        return options.models[profile] ?? []
    }

    private var validation: String? { draft.validationError(live: options.compaction) }

    private func group<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.textMuted)
            content()
        }
        .padding(.top, 20)
    }

    private func labelled<Content: View>(_ label: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
            content()
        }
    }

    private var variantGroup: some View {
        group("Variant") {
            TextField("Name", text: $draft.name)
                .textFieldStyle(.field)
                .controlSize(.large)
            HStack(spacing: 10) {
                labelled("Profile") {
                    LabSelect(title: profileName, maxWidth: .infinity) {
                        ForEach(options.profiles) { profile in
                            Button(profile.name) {
                                draft.profileId = profile.id
                                draft.model = nil
                            }
                        }
                    }
                }
                labelled("Model") {
                    LabSelect(title: draft.model ?? "Profile default", maxWidth: .infinity) {
                        Button("Profile default") { draft.model = nil }
                        ForEach(models, id: \.self) { model in
                            Button(model) { draft.model = model }
                        }
                    }
                }
            }
            .padding(.top, 4)
        }
    }

    private var profileName: String {
        let id = draft.profileId ?? options.initialProfileID
        return options.profiles.first { $0.id == id }?.name ?? "Profile"
    }

    private var promptLayers: some View {
        group("Prompt layers") {
            VStack(spacing: 0) {
                layerRow(
                    "Main prompt (AGENTS.md)", layer: .agent, edited: draft.agentPrompt != nil,
                    text: $agentPrompt, live: "Live prompt is used"
                ) { draft.setAgentPrompt($0, live: options.agentPrompt) }
                Divider().overlay(Theme.border)
                layerRow(
                    "User preferences (USER.md)", layer: .user, edited: draft.userPreferences != nil,
                    text: $userPreferences, live: "Live preferences are used"
                ) { draft.setUserPreferences($0, live: options.userPreferences) }
            }
        }
    }

    private func layerRow(
        _ title: String, layer: Layer, edited: Bool, text: Binding<String>, live: String,
        apply: @escaping (String) -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(title).font(.system(size: Theme.secondary))
                LabTag(text: edited ? "Edited" : "Live")
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 6))
                Spacer()
                Button(openLayers.contains(layer) ? "Hide" : "Edit") {
                    if openLayers.contains(layer) { openLayers.remove(layer) } else { openLayers.insert(layer) }
                }
                .buttonStyle(.labLink)
            }
            if openLayers.contains(layer) {
                TextEditor(text: text)
                    .font(.system(size: 11.5, design: .monospaced))
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .frame(height: 96)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
                    .help(live)
                    .onChange(of: text.wrappedValue) { _, value in apply(value) }
            }
        }
        .padding(.vertical, 8)
    }

    private var skills: some View {
        group("Skills · \(options.skills.filter { draft.includes(skill: $0) }.count) of \(options.skills.count)") {
            toggleList(options.skills) { skill in
                Binding(
                    get: { draft.includes(skill: skill) },
                    set: { _ in draft.toggle(skill: skill, available: options.skills) }
                )
            }
        }
    }

    private var tools: some View {
        group("Tools · \(options.tools.filter { draft.includes(tool: $0) }.count) of \(options.tools.count)") {
            toggleList(options.tools) { tool in
                Binding(
                    get: { draft.includes(tool: tool) },
                    set: { _ in draft.toggle(tool: tool, available: options.tools) }
                )
            }
            Text("request_user_input, skill_search and skill_load are blocked in Trials.")
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
        }
    }

    private func toggleList(_ names: [String], isOn: @escaping (String) -> Binding<Bool>) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(names.enumerated()), id: \.element) { index, name in
                if index > 0 { Divider().overlay(Theme.border) }
                HStack {
                    Text(name).font(.system(size: Theme.secondary))
                    Spacer()
                    Toggle(name, isOn: isOn(name)).labelsHidden()
                }
                .frame(minHeight: 34)
            }
        }
    }

    private var compaction: some View {
        group("Compaction") {
            HStack(alignment: .top, spacing: 10) {
                labelled("Max context tokens") {
                    TextField("", value: $draft.maxContextTokens, format: .number,
                              prompt: Text(options.compaction.maxContextTokens.formatted()))
                        .textFieldStyle(.field)
                }
                .frame(maxWidth: .infinity)
                labelled("Threshold") {
                    TextField("", value: $draft.threshold, format: .number,
                              prompt: Text(options.compaction.threshold.formatted()))
                        .textFieldStyle(.field)
                }
                .frame(maxWidth: .infinity)
                labelled("Keep recent") {
                    TextField("", value: $draft.keepRecent, format: .number,
                              prompt: Text(options.compaction.keepRecent.formatted()))
                        .textFieldStyle(.field)
                }
                .frame(maxWidth: .infinity)
            }
        }
    }

    private func savedTokens(_ saved: VariantSaved) -> some View {
        func row(_ label: String, _ value: String, tint: Color = Theme.text) -> some View {
            HStack {
                Text(label).foregroundStyle(Theme.textMuted)
                Spacer()
                Text(value).fontWeight(.semibold).monospacedDigit().foregroundStyle(tint)
            }
            .font(.system(size: 12.5))
            .padding(.vertical, 2)
        }
        let total = saved.deltaFromDefault.total
        return VStack(alignment: .leading, spacing: 2) {
            Text("Static prompt tokens")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.textMuted)
                .padding(.bottom, 4)
            row("Total", saved.variant.tokens.total.formatted())
            row("vs the live default", TokenDelta.signed(total), tint: total > 0 ? Theme.attention : total < 0 ? Theme.success : Theme.text)
            HStack(spacing: 10) {
                ForEach(saved.deltaFromDefault.parts, id: \.label) { part in
                    Text("\(part.label) \(TokenDelta.signed(part.tokens))")
                }
            }
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.textSubtle)
            .padding(.vertical, 4)
            ForEach(saved.deltas, id: \.variantId) { other in
                row("vs \(other.name)", TokenDelta.signed(other.tokens.total))
            }
            if !saved.created {
                Text("Identical to an existing Variant; it was kept.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
        }
        .padding(EdgeInsets(top: 12, leading: 14, bottom: 12, trailing: 14))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .padding(.top, 22)
        .padding(.bottom, 10)
    }

    private var footer: some View {
        HStack(spacing: 8) {
            if let validation {
                Text(validation)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.attention)
            }
            Spacer()
            Button(lastSaved == nil ? "Cancel" : "Done") { dismiss() }
            Button(lastSaved == nil ? "Save" : "Save again") {
                Task {
                    guard let api = store.api else { return }
                    saving = true
                    defer { saving = false }
                    if let saved = await store.experiments.save(draft, api: api) {
                        lastSaved = saved
                        if saved.variant.usedAt == nil { draft.replacing = saved.variant.id }
                    }
                }
            }
            .buttonStyle(.primary)
            .keyboardShortcut(.defaultAction)
            .disabled(validation != nil || saving)
        }
        .padding(EdgeInsets(top: 14, leading: 24, bottom: 18, trailing: 24))
        .overlay(alignment: .top) { Rectangle().fill(Theme.border).frame(height: 1) }
    }
}
