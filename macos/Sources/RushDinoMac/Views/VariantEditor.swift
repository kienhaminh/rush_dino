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
    @State private var editingAgentPrompt = false
    @State private var editingUserPreferences = false
    @State private var lastSaved: VariantSaved?
    @State private var saving = false

    private var options: Experiments.Options { store.experiments.options }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section("Variant") {
                    TextField("Name", text: $draft.name)
                    Picker("Profile", selection: Binding(
                        get: { draft.profileId ?? options.defaultProfileID },
                        set: { draft.profileId = $0; draft.model = nil }
                    )) {
                        ForEach(options.profiles) { Text($0.name).tag(Optional($0.id)) }
                    }
                    Picker("Model", selection: $draft.model) {
                        Text("Profile default").tag(String?.none)
                        ForEach(models, id: \.self) { Text($0).tag(Optional($0)) }
                    }
                }
                Section("Prompt layers") {
                    promptEditor("Main prompt (AGENTS.md)", text: $agentPrompt, live: options.agentPrompt,
                                 expanded: $editingAgentPrompt) {
                        draft.setAgentPrompt($0, live: options.agentPrompt)
                    }
                    promptEditor("User preferences (USER.md)", text: $userPreferences, live: options.userPreferences,
                                 expanded: $editingUserPreferences) {
                        draft.setUserPreferences($0, live: options.userPreferences)
                    }
                }
                Section("Skills · \(options.skills.filter { draft.includes(skill: $0) }.count) of \(options.skills.count)") {
                    ForEach(options.skills, id: \.self) { skill in
                        Toggle(skill, isOn: Binding(
                            get: { draft.includes(skill: skill) },
                            set: { _ in draft.toggle(skill: skill, available: options.skills) }
                        ))
                        .toggleStyle(.tickBox)
                    }
                }
                Section("Tools · \(options.tools.filter { draft.includes(tool: $0) }.count) of \(options.tools.count)") {
                    ForEach(options.tools, id: \.self) { tool in
                        Toggle(tool, isOn: Binding(
                            get: { draft.includes(tool: tool) },
                            set: { _ in draft.toggle(tool: tool, available: options.tools) }
                        ))
                        .toggleStyle(.tickBox)
                    }
                    Meta(text: "coding_agent, image and request_user_input are blocked in Trials.")
                }
                Section("Compaction") {
                    TextField("Max context tokens", value: $draft.maxContextTokens, format: .number,
                              prompt: Text(options.compaction.maxContextTokens.formatted()))
                    TextField("Threshold", value: $draft.threshold, format: .number,
                              prompt: Text(options.compaction.threshold.formatted()))
                    TextField("Keep recent", value: $draft.keepRecent, format: .number,
                              prompt: Text(options.compaction.keepRecent.formatted()))
                }
                if let lastSaved { Section("Static prompt tokens") { delta(lastSaved) } }
            }
            .formStyle(.grouped)
            footer
        }
        .frame(width: 560, height: 680)
        .onAppear {
            agentPrompt = draft.agentPrompt ?? options.agentPrompt ?? ""
            userPreferences = draft.userPreferences ?? options.userPreferences ?? ""
        }
    }

    private var models: [String] {
        guard let profile = draft.profileId ?? options.defaultProfileID else { return [] }
        return options.models[profile] ?? []
    }

    private var validation: String? { draft.validationError(live: options.compaction) }

    private func promptEditor(
        _ title: String,
        text: Binding<String>,
        live: String?,
        expanded: Binding<Bool>,
        apply: @escaping (String) -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text(title).font(.system(size: Theme.secondary, weight: .medium))
                StatusBadge(text: text.wrappedValue == (live ?? "") ? "Live" : "Edited",
                            tone: text.wrappedValue == (live ?? "") ? .neutral : .live)
                Spacer()
                Button(expanded.wrappedValue ? "Hide" : "Edit") { expanded.wrappedValue.toggle() }
                    .buttonStyle(.textLink)
                    .controlSize(.small)
            }
            if expanded.wrappedValue {
                TextEditor(text: text)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .frame(height: 90)
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
                    .onChange(of: text.wrappedValue) { _, value in apply(value) }
            }
        }
    }

    private func delta(_ saved: VariantSaved) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            LabeledContent("Total", value: saved.variant.tokens.total.formatted())
            LabeledContent("vs the live default", value: TokenDelta.signed(saved.deltaFromDefault.total))
            HStack(spacing: 10) {
                ForEach(saved.deltaFromDefault.parts, id: \.label) { part in
                    Meta(text: "\(part.label) \(TokenDelta.signed(part.tokens))")
                }
            }
            ForEach(saved.deltas, id: \.variantId) { other in
                LabeledContent("vs \(other.name)", value: TokenDelta.signed(other.tokens.total))
            }
            if !saved.created { Meta(text: "Identical to an existing Variant; it was kept.") }
        }
    }

    private var footer: some View {
        HStack {
            if let validation {
                Meta(text: validation).foregroundStyle(Theme.attention)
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
        .padding(16)
    }
}
