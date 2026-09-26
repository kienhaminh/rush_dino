import AppKit
import RushDinoCore
import SwiftUI
import UniformTypeIdentifiers

/// Composer: the console field where the operator talks to the agent.
/// Return sends; ⇧↩ inserts a newline. While a run is live the send button
/// becomes Stop (⌘.).
///
/// Layout is a rectangular box: text area on top, action bar below
/// (+ on the left, model picker next to send on the right).
struct ComposerView: View {
    @Bindable var store: AppStore
    var focused: FocusState<Bool>.Binding
    @State private var showFileImporter = false

    private var canSend: Bool {
        !store.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.isSending && store.booted
    }

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            VStack(spacing: 0) {
                ZStack(alignment: .topLeading) {
                    if store.composerText.isEmpty {
                        Text("Message RushDino")
                            .lineLimit(1)
                            .foregroundStyle(Theme.ash)
                            .padding(.leading, 5)
                            .allowsHitTesting(false)
                    }
                    TextEditor(text: $store.composerText)
                        .scrollContentBackground(.hidden)
                        .scrollIndicators(.never)
                        .focused(focused)
                        .onKeyPress(.return, phases: .down) { press in
                            handleReturn(press)
                        }
                        .frame(minHeight: 22, maxHeight: 132)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.system(size: Theme.body))
                .padding(.horizontal, 12)
                .padding(.top, 10)
                .padding(.bottom, 6)

                Rectangle()
                    .fill(Theme.ridge)
                    .frame(height: 1)

                HStack(spacing: 8) {
                    addMenu
                    if let metrics = store.latestMetrics {
                        ContextUsageView(metrics: metrics)
                    }
                    Spacer(minLength: 8)
                    Meta(text: store.isSending ? "⌘. stop" : "↩ send · ⇧↩ newline")
                        .opacity(canSend || store.canStopRun ? 1 : 0)
                    profilePicker
                    sendButton
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
            }
            .background(Theme.muted, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.ridge))
        }
        .frame(maxWidth: Theme.column)
        .frame(maxWidth: .infinity)
        .onAppear { focused.wrappedValue = true }
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.item],
            allowsMultipleSelection: true
        ) { result in
            if case .success(let urls) = result {
                insertToken(urls.map { quoted($0.path) }.joined(separator: " "))
                focused.wrappedValue = true
            }
        }
    }

    /// + menu: attach context (skill trigger, file path) into the text.
    private var addMenu: some View {
        Menu {
            Button {
                insertToken("/")
                focused.wrappedValue = true
            } label: {
                Label("Choose skill…", systemImage: "sparkles")
            }
            Button {
                showFileImporter = true
            } label: {
                Label("Attach file…", systemImage: "paperclip")
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 13, weight: .semibold))
                .frame(width: 26, height: 26)
                .background(Theme.ridge, in: RoundedRectangle(cornerRadius: 7))
                .foregroundStyle(Theme.bone)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .disabled(!store.booted || store.isSending)
        .hoverHint("Add skill or file")
    }

    private var sendButton: some View {
        Group {
            if store.isSending {
                // Separate button so ⌘↩ can never abort a run.
                Button(action: store.stopRun) {
                    ComposerButtonFace(symbol: "stop.fill", fill: Theme.bone, enabled: store.canStopRun)
                }
                .keyboardShortcut(".", modifiers: .command)
                .hoverHint("Stop (⌘.)")
                .disabled(!store.canStopRun)
            } else {
                Button(action: send) {
                    ComposerButtonFace(symbol: "arrow.up", fill: Theme.moss, enabled: canSend)
                }
                .keyboardShortcut(.return, modifiers: .command)
                .hoverHint("Send (↩)")
                .disabled(!canSend)
            }
        }
        .buttonStyle(.plain)
    }

    private func send() {
        store.sendMessage()
        focused.wrappedValue = true
    }

    /// Plain Return sends; Shift+Return falls through to insert a newline.
    /// Return while an input method is composing only commits the text.
    private func handleReturn(_ press: KeyPress) -> KeyPress.Result {
        if press.modifiers.contains(.shift) { return .ignored }
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() {
            return .ignored
        }
        if canSend { send() }
        return .handled
    }

    private func insertToken(_ token: String) {
        if store.composerText.isEmpty {
            store.composerText = token
        } else if store.composerText.hasSuffix(" ") || store.composerText.hasSuffix("\n") {
            store.composerText += token
        } else {
            store.composerText += " " + token
        }
    }

    private func quoted(_ path: String) -> String {
        path.contains(" ") ? "\"\(path)\"" : path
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
                store.switchChatModel(profileID: profile.id, model: model.id)
            } label: {
                HStack {
                    Text(model.displayName)
                    if profile.id == store.defaultProfileID, model.id == profile.defaultModel {
                        Image(systemName: "checkmark")
                    }
                }
            }
        }
    }

    /// Model picker: the active profile, or a pointer to Settings when no
    /// provider key is configured yet.
    @ViewBuilder private var profilePicker: some View {
        if store.profiles.isEmpty {
            Button(store.profilesLoading ? "Loading models…" : "Set up an AI key…") {
                store.openSettings()
            }
            .buttonStyle(.borderless)
            .controlSize(.small)
            .foregroundStyle(Theme.ash)
            .disabled(store.profilesLoading || !store.booted)
        } else {
            Menu {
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
                Button("Manage keys…") { store.openSettings() }
            } label: {
                HStack(spacing: 4) {
                    if store.profileSwitchPending {
                        ProgressView().controlSize(.mini)
                    } else {
                        Image(systemName: "sparkles")
                    }
                    Text(store.currentProfile?.providerTitle ?? "Model")
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .lineLimit(1)
                    Meta(text: store.currentProfile?.defaultModel ?? "")
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.system(size: 9))
                        .foregroundStyle(Theme.ash)
                }
                .foregroundStyle(Theme.bone)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .controlSize(.small)
            .disabled(store.isSending || store.profileSwitchPending || !store.booted)
            .help("Switch the chat model")
        }
    }
}

/// Context fill and prompt-cache hit rate of the last turn.
private struct ContextUsageView: View {
    let metrics: ConversationMetrics

    var body: some View {
        HStack(spacing: 8) {
            if let contextTokens = metrics.contextTokens {
                HStack(spacing: 4) {
                    if let fraction = metrics.contextFraction {
                        ContextRing(fraction: fraction)
                    }
                    Meta(text: metrics.limitTokens.map { "\(compact(contextTokens)) / \(compact($0))" }
                        ?? compact(contextTokens))
                }
            }
            Meta(text: metrics.cacheHitRatio.map { "cache \(Int(($0 * 100).rounded()))%" } ?? "cache —")
        }
        .lineLimit(1)
        .help(details)
    }

    private var details: String {
        var lines: [String] = []
        if let contextTokens = metrics.contextTokens {
            let limit = metrics.limitTokens.map { " of \($0.formatted())" } ?? ""
            lines.append("Context: \(contextTokens.formatted())\(limit) tokens (\(metrics.model))")
        }
        lines.append("Last turn input: \(metrics.promptTokens.formatted()) tokens")
        if let read = metrics.cacheReadTokens {
            lines.append("Cache read: \(read.formatted())")
            if let write = metrics.cacheWriteTokens { lines.append("Cache write: \(write.formatted())") }
            lines.append("Uncached: \(max(metrics.promptTokens - read - (metrics.cacheWriteTokens ?? 0), 0).formatted())")
        } else {
            lines.append("Prompt caching not reported by this provider")
        }
        return lines.joined(separator: "\n")
    }

    private func compact(_ value: Int) -> String {
        switch value {
        case ..<1_000: return "\(value)"
        case ..<10_000: return String(format: "%.1fk", Double(value) / 1_000)
        case ..<1_000_000: return "\(value / 1_000)k"
        default: return String(format: "%.2gM", Double(value) / 1_000_000)
        }
    }
}

private struct ContextRing: View {
    let fraction: Double

    var body: some View {
        ZStack {
            Circle().stroke(Theme.ridge, lineWidth: 2)
            Circle()
                .trim(from: 0, to: fraction)
                .stroke(fraction > 0.8 ? Color.orange : Theme.moss, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: 11, height: 11)
    }
}

private struct ComposerButtonFace: View {
    let symbol: String
    let fill: Color
    let enabled: Bool

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: 12, weight: .bold))
            .frame(width: 26, height: 26)
            .background(enabled ? fill : Theme.ridge, in: RoundedRectangle(cornerRadius: 7))
            .foregroundStyle(enabled ? Theme.ink : Theme.ash)
    }
}
