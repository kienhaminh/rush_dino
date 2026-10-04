import RushDinoCore
import SwiftUI

/// Model picker: the active profile's model, or a pointer to Settings when no provider key is
/// configured yet. `chip` shows the model name; `icon` only the glyph, with the name in its tooltip.
struct ModelPickerMenu: View {
    enum Style { case chip, icon }

    @Bindable var store: AppStore
    var style: Style = .chip
    var diameter: CGFloat = 30

    @State private var hovering = false

    var body: some View {
        if store.profiles.isEmpty {
            Button(store.profilesLoading ? "Loading models…" : "Set up an AI key…") {
                store.openSettings(.providers)
            }
            .buttonStyle(.textLink)
            .font(.system(size: 12))
            .disabled(store.profilesLoading || !store.booted)
        } else {
            menu
        }
    }

    private var model: String { store.currentProfile?.defaultModel ?? "none" }

    private var summary: String {
        if store.autoModelUnavailable { return "Model: Auto needs a TypeSafe key, so \(model) runs instead" }
        if store.isAutoModel { return "Model: Auto (Jev router) · Base: \(model)" }
        return "Model: \(model) · Effort: \(store.currentThinkingLevel.capitalized)"
    }

    private var menu: some View {
        Menu {
            Section("Mode") {
                Button {
                    store.setModelSelection(store.isAutoModel ? "manual" : "auto")
                } label: {
                    HStack {
                        Text(store.hasTypeSafeKey == false ? "Auto (Jev router, needs a TypeSafe key)" : "Auto (Jev router)")
                        if store.isAutoModel {
                            Image(systemName: "checkmark")
                        }
                    }
                }
            }
            Section("Reasoning Effort") {
                if store.isAutoModel {
                    Text("Effort decided automatically by Jev")
                } else {
                    ForEach(["low", "medium", "high"], id: \.self) { effort in
                        Button {
                            store.setChatThinkingLevel(effort)
                        } label: {
                            HStack {
                                Text(effort.capitalized)
                                if store.currentThinkingLevel.lowercased() == effort {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                }
            }
            ForEach(groupedProfiles, id: \.title) { group in
                Section(group.title) {
                    if group.profiles.count == 1, let profile = group.profiles.first {
                        modelRows(for: profile)
                    } else {
                        ForEach(group.profiles) { profile in
                            Menu(profile.name) {
                                modelRows(for: profile)
                            }
                        }
                    }
                }
            }
            Divider()
            Button("Manage keys…") { store.openSettings(.providers) }
        } label: {
            switch style {
            case .chip:
                HStack(spacing: 6) {
                    if store.profileSwitchPending {
                        ProgressView().controlSize(.mini)
                    } else if store.autoModelUnavailable {
                        Image(systemName: "exclamationmark.triangle").font(.system(size: 11))
                    } else if store.isAutoModel {
                        Image(systemName: "sparkles").font(.system(size: 11))
                    } else {
                        Image(systemName: "cpu").font(.system(size: 11))
                    }
                    Text(store.isAutoModel ? "Auto (\(model))" : model)
                        .font(.system(size: 11.5, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Image(systemName: "chevron.down").font(.system(size: 8, weight: .semibold))
                }
                .foregroundStyle(Theme.textMuted)
                .padding(.leading, 9)
                .padding(.trailing, 10)
                .frame(height: 30)
                .background(hovering ? Theme.hover : .clear, in: Capsule())
                .contentShape(Capsule())
                .onHover { hovering = $0 }
            case .icon:
                Image(systemName: store.autoModelUnavailable ? "exclamationmark.triangle" : store.isAutoModel ? "sparkles" : "cpu").font(.system(size: 14))
            }
        }
        .menuStyle(.button)
        .modifier(PickerButtonStyle(style: style, diameter: diameter))
        .menuIndicator(.hidden)
        .fixedSize()
        .disabled(store.isSending || store.profileSwitchPending || !store.booted)
        .help(summary)
        .accessibilityLabel(summary)
    }

    /// Profiles grouped by provider so the menu reads OpenAI / Anthropic /
    /// Ollama instead of one flat list. Known providers keep a fixed order;
    /// anything else sorts alphabetically after them.
    private var groupedProfiles: [(title: String, profiles: [ProviderProfileSummary])] {
        let order = ["openai", "anthropic", "ollama"]
        let groups = Dictionary(grouping: store.profiles, by: \.providerKind)
        var result: [(String, [ProviderProfileSummary])] = order.compactMap { key in
            guard let items = groups[key] else { return nil }
            return (items.first?.providerTitle ?? key.capitalized, items)
        }
        let rest = groups.keys.filter { !order.contains($0) }.sorted().compactMap { key -> (String, [ProviderProfileSummary])? in
            guard let items = groups[key] else { return nil }
            return (items.first?.providerTitle ?? key.capitalized, items)
        }
        result.append(contentsOf: rest)
        return result
    }

    /// All models of one profile: the live catalog when loaded, otherwise
    /// the profile's own default model so the menu still works cold.
    @ViewBuilder private func modelRows(for profile: ProviderProfileSummary) -> some View {
        let models = store.availableModels[profile.id]
            ?? [AvailableModel(id: profile.defaultModel, name: nil)]
        ForEach(models) { model in
            Button {
                if store.isAutoModel {
                    store.setModelSelection("manual")
                }
                store.switchChatModel(profileID: profile.id, model: model.id)
            } label: {
                HStack {
                    Text(model.displayName)
                    if !store.isAutoModel, profile.id == store.defaultProfileID, model.id == profile.defaultModel {
                        Image(systemName: "checkmark")
                    }
                }
            }
        }
    }
}

private struct PickerButtonStyle: ViewModifier {
    let style: ModelPickerMenu.Style
    let diameter: CGFloat

    func body(content: Content) -> some View {
        switch style {
        case .chip: content.buttonStyle(.plain)
        case .icon: content.buttonStyle(.circleGhost(diameter: diameter))
        }
    }
}
