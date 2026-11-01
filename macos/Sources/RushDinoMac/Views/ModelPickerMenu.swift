import RushDinoCore
import SwiftUI

/// Per-turn model picker. `chip` shows the model name; `icon` only the glyph, with the name in its tooltip.
struct ModelPickerMenu: View {
    enum Style { case chip, icon }

    @Bindable var store: AppStore
    var style: Style = .chip
    var diameter: CGFloat = 30

    @State private var hovering = false

    var body: some View {
        if store.needsProviderConnection {
            Button {
                store.openSettings(.providers)
            } label: {
                switch style {
                case .chip:
                    Text(store.profilesLoading ? "Loading models…" : "Connect a provider to start")
                        .font(.system(size: 12))
                case .icon:
                    Image(systemName: "exclamationmark.triangle")
                        .font(.system(size: 14))
                }
            }
            .modifier(ProviderConnectButtonStyle(style: style, diameter: diameter))
            .disabled(store.profilesLoading || !store.booted)
            .help("Connect a provider to start")
            .accessibilityLabel("Connect a provider to start")
        } else {
            menu
        }
    }

    private var model: String { store.currentChatModel ?? "No model selected" }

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
                    if store.chatPreferencePending {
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
        .disabled(store.isSending || store.chatPreferencePending || !store.booted)
        .help(summary)
        .accessibilityLabel(summary)
    }

    /// Profiles grouped by provider so the menu reads OpenAI / Anthropic /
    /// OpenCode / OpenRouter / Ollama instead of one flat list. Known providers keep a fixed order;
    /// anything else sorts alphabetically after them.
    private var groupedProfiles: [(title: String, profiles: [ProviderProfileSummary])] {
        let order = ["openai", "anthropic", "opencode", "openrouter", "ollama"]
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
    /// the profile's own default model so the menu still works cold. Keep the
    /// default visible when a remote catalog omits it (for example, openrouter/auto).
    @ViewBuilder private func modelRows(for profile: ProviderProfileSummary) -> some View {
        let models = profile.modelOptions(catalog: store.availableModels[profile.id])
        ForEach(models) { model in
            Button {
                store.switchChatModel(profileID: profile.id, model: model.id)
            } label: {
                HStack {
                    Text(model.displayName)
                    ModelMetadataBadges(model: model)
                    if store.chatModelChoice == ProviderModelChoice(profileID: profile.id, model: model.id) {
                        Image(systemName: "checkmark")
                    }
                }
            }
        }
    }
}

struct ModelMetadataBadges: View {
    let model: AvailableModel

    var body: some View {
        HStack(spacing: 4) {
            if model.isNewFree {
                badge("New", text: Theme.accentText, fill: Theme.accentSurface)
            }
            if model.isFree {
                badge("Free", text: Theme.success, fill: Theme.successFill.opacity(0.12))
            }
            if model.isStealth {
                badge("Stealth", text: Theme.textMuted, fill: Theme.fill)
            }
        }
        .fixedSize()
        .help("New marks free models first detected within seven days. Stealth is a heuristic based on the model namespace or description, not verified model identity.")
    }

    private func badge(_ title: String, text: Color, fill: Color) -> some View {
        Text(title)
            .font(.system(size: 9.5, weight: .semibold))
            .foregroundStyle(text)
            .padding(.horizontal, 5)
            .padding(.vertical, 2)
            .background(fill, in: Capsule())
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

private struct ProviderConnectButtonStyle: ViewModifier {
    let style: ModelPickerMenu.Style
    let diameter: CGFloat

    func body(content: Content) -> some View {
        switch style {
        case .chip:
            content.buttonStyle(.textLink)
        case .icon:
            content.buttonStyle(.circleGhost(diameter: diameter))
        }
    }
}
