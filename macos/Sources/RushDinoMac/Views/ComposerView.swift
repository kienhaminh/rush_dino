import AppKit
import RushDinoCore
import SwiftUI
import UniformTypeIdentifiers

/// Composer: the console field where the operator talks to the agent.
/// Return sends; ⇧↩ inserts a newline. While a run is live the send button
/// becomes Stop (⌘.).
///
/// Full chat uses a multiline box; the floating dock uses a single-row composer.
struct ComposerView: View {
    @Bindable var store: AppStore
    var focused: FocusState<Bool>.Binding
    var floating = false
    var compact = false
    @Environment(\.colorScheme) private var colorScheme
    @State private var showFileImporter = false
    @State private var editorWidth: CGFloat = 0

    private var canSend: Bool {
        !store.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.isSending && !store.chatBusy && !store.dictationController.isActive && store.booted
    }

    var body: some View {
        Group {
            if floating {
                floatingComposer
            } else {
                expandedComposer
            }
        }
        .frame(maxWidth: floating ? .infinity : Theme.column)
        .frame(maxWidth: .infinity)
        .overlay(alignment: .bottomTrailing) {
            if store.dictationController.hasPeerView {
                DictationPeerView(controller: store.dictationController)
                    .frame(width: 1, height: 1)
                    .clipped()
                    .opacity(0.01)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
        .onDisappear { store.cancelDictation() }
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

    private var expandedComposer: some View {
        let shape = RoundedRectangle(cornerRadius: 12)
        return VStack(alignment: .leading, spacing: 4) {
            VStack(spacing: 0) {
                ZStack(alignment: .topLeading) {
                    if store.composerText.isEmpty {
                        Text("Message RushDino…")
                            .lineLimit(1)
                            .foregroundStyle(Theme.textMuted)
                            .padding(.leading, 5)
                            .allowsHitTesting(false)
                    }
                    TextEditor(text: $store.composerText)
                        .font(.system(size: Theme.body))
                        .scrollContentBackground(.hidden)
                        .scrollIndicators(.never)
                        .focused(focused)
                        .disabled(store.dictationController.isActive)
                        .accessibilityLabel("Message RushDino")
                        .onKeyPress(.return, phases: .down) { press in
                            handleReturn(press)
                        }
                        .frame(height: editorHeight)
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { editorWidth = $0 }
                .font(.system(size: Theme.body))
                .padding(.horizontal, 12)
                .padding(.top, 14)
                .padding(.bottom, 2)

                if let status = store.dictationController.phase.statusMessage {
                    HStack(spacing: 6) {
                        if store.dictationController.phase.isActive {
                            AppIcon(store.dictationController.phase == .listening ? .waveform : .mic, size: 13)
                                .foregroundStyle(Theme.accent)
                        }
                        Text(status)
                            .foregroundStyle(store.dictationController.phase.isActive ? Theme.textMuted : Theme.danger)
                            .lineLimit(2)
                        Spacer(minLength: 0)
                    }
                    .font(.system(size: Theme.secondary))
                    .padding(.horizontal, 14)
                    .padding(.bottom, 8)
                }

                HStack(spacing: 6) {
                    addMenu
                    if let metrics = store.latestMetrics, !compact {
                        ContextUsageView(metrics: metrics)
                            .frame(height: 30)
                    }
                    Spacer(minLength: 8)
                    profilePicker
                    sendButton
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
            }
            .frame(maxWidth: .infinity, minHeight: 90, alignment: .top)
            .background(Theme.surface, in: shape)
            .overlay {
                shape.stroke(
                    focused.wrappedValue ? Theme.accent.opacity(0.65) : Theme.borderStrong,
                    lineWidth: focused.wrappedValue ? 1.5 : 1
                )
            }
            .shadow(color: colorScheme == .dark ? .clear : .black.opacity(0.06), radius: 12, y: 4)

            HStack {
                Spacer(minLength: 0)
                Meta(text: store.isSending ? "⌘. stop" : "↩ send · ⇧↩ newline")
                    .opacity(canSend || store.canStopRun ? 1 : 0)
                    .lineLimit(1)
            }
            .padding(.horizontal, 4)
            .frame(minHeight: 14)
        }
        .frame(maxWidth: .infinity)
        .animation(.easeOut(duration: 0.12), value: focused.wrappedValue)
    }

    private var editorHeight: CGFloat {
        guard editorWidth > 10 else { return 22 }
        let text = store.composerText.isEmpty ? " "
            : store.composerText + (store.composerText.hasSuffix("\n") ? " " : "")
        let bounds = (text as NSString).boundingRect(
            with: NSSize(width: editorWidth - 10, height: .greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: [.font: NSFont.systemFont(ofSize: Theme.body)]
        )
        return min(150, max(22, ceil(bounds.height) + 4))
    }

    private var floatingComposer: some View {
        HStack(spacing: 4) {
            addMenu
            TextField("Message RushDino…", text: $store.composerText)
                .font(.system(size: Theme.body))
                .textFieldStyle(.plain)
                .lineLimit(1)
                .focused(focused)
                .disabled(store.dictationController.isActive)
                .onSubmit { if canSend { send() } }
                .simultaneousGesture(TapGesture().onEnded { store.floatingChatExpanded = true })
                .onKeyPress(.downArrow) {
                    store.floatingChatExpanded = true
                    return .handled
                }
                .onChange(of: store.composerText) { _, _ in
                    if focused.wrappedValue { store.floatingChatExpanded = true }
                }
                .onKeyPress(.escape, phases: .down) { _ in
                    store.floatingChatExpanded = false
                    focused.wrappedValue = false
                    return .handled
                }
                .frame(minWidth: 56, maxWidth: .infinity)
                .layoutPriority(1)
            if store.decisionCount > 0 {
                Button { store.showDecisions() } label: {
                    Text("\(store.decisionCount)")
                        .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
                        .foregroundStyle(Theme.attention)
                        .padding(.horizontal, 7)
                        .frame(height: 22)
                        .background(Theme.attentionSurface, in: Capsule())
                }
                .buttonStyle(.plain)
                .help("Review pending decisions")
                .accessibilityLabel("\(store.decisionCount) pending decisions")
            }
            profilePicker
            dictationButton
            sendButton
        }
        .padding(.horizontal, 8)
        .frame(height: 52)
        .background(Theme.surface, in: Capsule())
        .overlay(Capsule().stroke(Theme.border))
        .shadow(color: .black.opacity(0.08), radius: 12, y: 4)
    }

    /// + menu: attach context (skill trigger, file path) into the text.
    @ViewBuilder
    private var addMenu: some View {
        if floating {
            Menu {
                attachmentMenuContent
            } label: {
                AppIcon(.plus, size: 14)
                    .foregroundStyle(Theme.textMuted)
                    .frame(width: 30, height: 30)
                    .contentShape(Circle())
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel("Add skill or file")
            .disabled(!store.booted || store.isSending || store.dictationController.isActive)
            .hoverHint("Add skill or file")
        } else {
            Menu {
                attachmentMenuContent
            } label: {
                AppIcon(.plus, size: 14)
                    .foregroundStyle(Theme.textMuted)
            }
            .menuStyle(.button)
            .buttonStyle(.ghost)
            .menuIndicator(.hidden)
            .fixedSize()
            .frame(width: 30, height: 30)
            .contentShape(Circle())
            .accessibilityLabel("Add skill or file")
            .disabled(!store.booted || store.isSending)
            .hoverHint("Add skill or file")
        }
    }

    @ViewBuilder private var attachmentMenuContent: some View {
        Button {
            insertToken("/")
            focused.wrappedValue = true
        } label: {
            Label("Choose skill…", icon: .sparkle)
        }
        .disabled(store.dictationController.isActive)
        Button {
            showFileImporter = true
        } label: {
            Label("Attach file…", icon: .paperclip)
        }
        .disabled(store.dictationController.isActive)
        Divider()
        dictationMenuItem
    }

    @ViewBuilder private var dictationMenuItem: some View {
        switch store.dictationController.phase {
        case .listening:
            Button(action: store.stopDictation) {
                Label("Stop dictation", icon: .stop)
            }
        case .requestingPermission, .checkingAvailability, .loading, .connecting:
            Button(action: store.cancelDictation) {
                Label("Cancel dictation startup", icon: .x)
            }
        case .finalizing:
            Label("Finishing dictation…", icon: .mic)
        case .idle, .error:
            Button(action: store.startDictation) {
                Label("Start dictation", icon: .mic)
            }
            .disabled(!store.booted || store.isSending || store.chatBusy)
        }
    }

    @ViewBuilder private var dictationButton: some View {
        switch store.dictationController.phase {
        case .listening:
            Button(action: store.stopDictation) {
                AppIcon(.stop, size: 11)
            }
            .buttonStyle(.secondarySquare)
            .help("Stop dictation")
            .accessibilityLabel("Stop dictation")
        case .finalizing:
            ProgressView().controlSize(.small).frame(width: 30, height: 28)
        case .requestingPermission, .checkingAvailability, .loading, .connecting:
            Button(action: store.cancelDictation) {
                AppIcon(.x, size: 11)
            }
            .buttonStyle(.secondarySquare)
            .help("Cancel dictation startup")
            .accessibilityLabel("Cancel dictation startup")
        case .idle, .error:
            Button(action: store.startDictation) {
                AppIcon(.mic, size: 12)
            }
            .buttonStyle(.secondarySquare)
            .help("Start dictation")
            .accessibilityLabel("Start dictation")
            .disabled(!store.booted || store.isSending || store.chatBusy)
        }
    }

    private var sendButton: some View {
        Group {
            if floating {
                if store.isSending {
                    Button(action: store.stopRun) { sendLabel(symbol: .stop) }
                        .buttonStyle(.plain)
                        .keyboardShortcut(".", modifiers: .command)
                        .hoverHint("Stop (⌘.)")
                        .accessibilityLabel("Stop run")
                        .disabled(!store.canStopRun)
                } else {
                    Button(action: send) { sendLabel(symbol: .up) }
                        .buttonStyle(.plain)
                        .keyboardShortcut(.return, modifiers: .command)
                        .hoverHint("Send (⌘↩)")
                        .accessibilityLabel("Send message")
                        .disabled(!canSend)
                }
            } else if store.isSending {
                // Separate button so ⌘↩ can never abort a run.
                Button(action: store.stopRun) { sendLabel(symbol: .stop) }
                    .buttonStyle(.plain)
                    .keyboardShortcut(".", modifiers: .command)
                    .hoverHint("Stop (⌘.)")
                    .accessibilityLabel("Stop run")
                    .disabled(!store.canStopRun)
            } else {
                Button(action: send) { sendLabel(symbol: .up) }
                    .buttonStyle(.plain)
                    .keyboardShortcut(.return, modifiers: .command)
                    .hoverHint("Send (↩)")
                    .accessibilityLabel("Send message")
                    .disabled(!canSend)
            }
        }
    }

    private func sendLabel(symbol: AppIcon.Name) -> some View {
        AppIcon(symbol, size: 15)
            .foregroundStyle(Theme.controlText)
            .frame(width: 30, height: 30)
            .background(Theme.controlFill, in: Circle())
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
                        AppIcon(.check)
                    }
                }
            }
        }
    }

    /// Model picker: the active profile, or a pointer to Settings when no
    /// provider key is configured yet.
    @ViewBuilder private var profilePicker: some View {
        if store.profiles.isEmpty {
            if floating {
                Button(action: store.openSettings) {
                    AppIcon(.key, size: 12)
                        .frame(width: 30, height: 30)
                        .background(Theme.fill, in: Circle())
                }
                .buttonStyle(.plain)
                .disabled(store.profilesLoading || !store.booted)
                .help(store.profilesLoading ? "Loading models…" : "Set up an AI key")
            } else {
                Button(store.profilesLoading ? "Loading models…" : "Set up an AI key…") {
                    store.openSettings()
                }
                .buttonStyle(.textLink)
                .controlSize(.small)
                .frame(height: 30)
                .disabled(store.profilesLoading || !store.booted)
            }
        } else if floating {
            Menu { profileMenuContent } label: { floatingProfileLabel }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .fixedSize()
                .disabled(store.isSending || store.profileSwitchPending || !store.booted)
                .help("Switch the chat model")
        } else {
            Menu { profileMenuContent } label: { regularProfileLabel }
                .menuStyle(.button)
                .buttonStyle(.ghost)
                .menuIndicator(.hidden)
                .controlSize(.regular)
                .frame(height: 30)
                .disabled(store.isSending || store.profileSwitchPending || !store.booted)
                .help("Switch the chat model")
        }
    }

    @ViewBuilder private var profileMenuContent: some View {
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
    }

    private var regularProfileLabel: some View {
        HStack(spacing: 6) {
            if store.profileSwitchPending {
                ProgressView().controlSize(.mini)
            } else {
                AppIcon(.chip, size: 14)
            }
            Text(store.currentProfile?.defaultModel ?? "Model")
                .font(.system(size: 11.5, design: .monospaced))
                .lineLimit(1)
                .truncationMode(.middle)
            AppIcon(.chevD, size: 12)
                .foregroundStyle(Theme.textMuted)
        }
        .foregroundStyle(Theme.text)
    }

    private var floatingProfileLabel: some View {
        HStack(spacing: 5) {
            if store.profileSwitchPending {
                ProgressView().controlSize(.mini)
            } else {
                AppIcon(.chip, size: 14)
            }
            Text(store.currentProfile?.defaultModel ?? "Model")
                .font(.system(size: 11.5, design: .monospaced))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: 98)
            AppIcon(.chevD, size: 12)
                .foregroundStyle(Theme.textMuted)
        }
        .foregroundStyle(Theme.textMuted)
        .padding(.horizontal, 7)
        .frame(height: 30)
        .contentShape(Capsule())
    }
}

/// Context fill and prompt-cache hit rate of the last turn.
private struct ContextUsageView: View {
    let metrics: ConversationMetrics

    var body: some View {
        HStack(spacing: 5) {
            if let fraction = metrics.contextFraction {
                ContextRing(fraction: fraction)
            }
            Text(usageLabel)
                .font(.system(size: 12))
                .foregroundStyle(Theme.textMuted)
        }
        .lineLimit(1)
        .help(details)
    }

    private var usageLabel: String {
        var parts: [String] = []
        if let contextTokens = metrics.contextTokens {
            parts.append(metrics.limitTokens.map { "\(compact(contextTokens)) / \(compact($0))" }
                ?? compact(contextTokens))
        }
        parts.append(metrics.cacheHitRatio.map { "cache \(Int(($0 * 100).rounded()))%" } ?? "cache —")
        return parts.joined(separator: " · ")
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
            Circle().stroke(Theme.borderStrong, lineWidth: 2.5)
            Circle()
                .trim(from: 0, to: fraction)
                .stroke(fraction > 0.8 ? Theme.attention : Theme.textSubtle, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: 14, height: 14)
    }
}
