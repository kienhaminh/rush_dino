import AppKit
import RushDinoCore
import SwiftUI
import UniformTypeIdentifiers

/// Composer: the floating box where the operator talks to the agent.
/// Return sends; ⇧↩ inserts a newline. While a run is live the send button
/// becomes Stop (⌘.).
///
/// The text area grows from one line to 150 pt; the row under it holds + on the left, the
/// context gauge, and the dictation and send controls on the right.
struct ComposerView: View {
    @Bindable var store: AppStore
    var focused: FocusState<WorkspaceInput?>.Binding
    @State private var showFileImporter = false

    private var canSend: Bool {
        !store.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.isSending && !store.dictationController.isActive && store.canSendChat
    }

    var body: some View {
        box
            .overlay(alignment: .bottomTrailing) {
                if canSend || store.canStopRun {
                    Text(store.isSending ? "⌘. stop" : "↩ send · ⇧↩ newline")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textSubtle)
                        .padding(.trailing, 6)
                        .offset(y: 15)
                        .allowsHitTesting(false)
                }
            }
        .frame(maxWidth: Theme.column)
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
        .task {
            await Task.yield()
            if !store.searchVisible { focused.wrappedValue = .composer }
        }
        .onDisappear { store.cancelDictation() }
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.item],
            allowsMultipleSelection: true
        ) { result in
            if case .success(let urls) = result {
                insertToken(urls.map { quoted($0.path) }.joined(separator: " "))
                focused.wrappedValue = .composer
            }
        }
    }

    private var box: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg)
        return VStack(alignment: .leading, spacing: 0) {
            ZStack(alignment: .topLeading) {
                if store.composerText.isEmpty {
                    Text("Message RushDino…")
                        .lineLimit(1)
                        .foregroundStyle(Theme.textSubtle)
                        .padding(.leading, 5)
                        .allowsHitTesting(false)
                }
                TextEditor(text: $store.composerText)
                    .accessibilityLabel("Message RushDino")
                    .scrollContentBackground(.hidden)
                    .scrollIndicators(.never)
                    .focused(focused, equals: .composer)
                    .focusEffectDisabled()
                    .disabled(store.dictationController.isActive)
                    .onKeyPress(.return, phases: .down) { press in
                        handleReturn(press)
                    }
                    .frame(minHeight: 22, maxHeight: 150)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .font(.system(size: 14))
            .padding(.leading, 1)
            .padding(.top, 6)
            .padding(.trailing, 8)

            if let status = store.dictationController.phase.statusMessage {
                HStack(spacing: 6) {
                    if store.dictationController.phase.isActive {
                        Image(systemName: store.dictationController.phase == .listening ? "waveform" : "mic")
                            .foregroundStyle(Theme.accent)
                    }
                    Text(status)
                        .foregroundStyle(store.dictationController.phase.isActive ? Theme.textMuted : Theme.danger)
                        .lineLimit(2)
                    Spacer(minLength: 0)
                }
                .font(.system(size: Theme.secondary))
                .padding(.top, 8)
            }

            HStack(spacing: 6) {
                addMenu
                if let metrics = store.latestMetrics {
                    ContextUsageView(metrics: metrics)
                }
                Spacer(minLength: 8)
                if store.needsProviderConnection { ConnectProviderButton(store: store) }
                dictationButton
                sendButton
            }
            .padding(.top, 8)
            .padding(.leading, -2)
        }
        .padding(8)
        .background(Theme.surface, in: shape)
        .overlay {
            shape.strokeBorder(focused.wrappedValue == .composer ? Theme.accent.opacity(0.7) : Theme.borderStrong, lineWidth: 1)
        }
    }

    /// + menu: attach context (skill trigger, file path) into the text.
    private var addMenu: some View {
        Menu {
            Button {
                insertToken("/")
                focused.wrappedValue = .composer
            } label: {
                Label("Choose skill…", systemImage: "sparkles")
            }
            Button {
                showFileImporter = true
            } label: {
                Label("Attach file…", systemImage: "paperclip")
            }
        } label: {
            Image(systemName: "plus").font(.system(size: 14))
        }
        .menuStyle(.button)
        .buttonStyle(.circleGhost)
        .menuIndicator(.hidden)
        .fixedSize()
        .disabled(!store.booted || store.isSending || store.dictationController.isActive)
        .hoverHint("Add skill or file")
    }

    @ViewBuilder private var dictationButton: some View {
        switch store.dictationController.phase {
        case .listening:
            Button(action: store.stopDictation) {
                Image(systemName: "stop.fill").font(.system(size: 11, weight: .bold))
            }
            .buttonStyle(.circleGhost)
            .help("Stop dictation")
        case .finalizing:
            ProgressView().controlSize(.small).frame(width: 30, height: 30)
        case .requestingPermission, .checkingAvailability, .loading, .connecting:
            Button(action: store.cancelDictation) {
                Image(systemName: "xmark").font(.system(size: 11, weight: .semibold))
            }
            .buttonStyle(.circleGhost)
            .help("Cancel dictation startup")
        case .idle, .error:
            Button(action: store.startDictation) {
                Image(systemName: "mic").font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.circleGhost)
            .help("Start dictation")
            .disabled(!store.booted || store.isSending || store.chatBusy)
        }
    }

    private var sendButton: some View {
        Group {
            if store.isSending {
                // Separate button so ⌘↩ can never abort a run.
                Button(action: store.stopRun) {
                    Image(systemName: "stop.fill").font(.system(size: 11, weight: .bold))
                }
                .buttonStyle(.send)
                .keyboardShortcut(".", modifiers: .command)
                .hoverHint("Stop (⌘.)")
                .disabled(!store.canStopRun)
            } else {
                Button(action: send) {
                    Image(systemName: "arrow.up").font(.system(size: 12, weight: .bold))
                }
                .buttonStyle(.send)
                .keyboardShortcut(.return, modifiers: .command)
                .hoverHint("Send (↩)")
                .disabled(!canSend)
            }
        }
    }

    private func send() {
        store.sendMessage()
        focused.wrappedValue = .composer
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
}

/// Sending is off until a provider is connected; this is the way there from the composer or dock.
struct ConnectProviderButton: View {
    @Bindable var store: AppStore
    var iconOnly = false
    var diameter: CGFloat = 30

    var body: some View {
        Button {
            store.openSettings(.providers)
        } label: {
            if iconOnly {
                Image(systemName: "exclamationmark.triangle").font(.system(size: 14))
            } else {
                Text("Connect a provider to start").font(.system(size: 12))
            }
        }
        .modifier(ConnectProviderButtonStyle(iconOnly: iconOnly, diameter: diameter))
        .disabled(store.profilesLoading || !store.booted)
        .help("Connect a provider to start")
        .accessibilityLabel("Connect a provider to start")
    }
}

private struct ConnectProviderButtonStyle: ViewModifier {
    let iconOnly: Bool
    let diameter: CGFloat

    func body(content: Content) -> some View {
        if iconOnly {
            content.buttonStyle(.circleGhost(diameter: diameter))
        } else {
            content.buttonStyle(.textLink)
        }
    }
}

/// Context fill and prompt-cache hit rate of the last turn.
private struct ContextUsageView: View {
    let metrics: ConversationMetrics

    var body: some View {
        HStack(spacing: 7) {
            if let fraction = metrics.contextFraction {
                ContextRing(fraction: fraction)
            }
            Text(summary)
                .font(.system(size: 12))
                .monospacedDigit()
                .foregroundStyle(Theme.textSubtle)
                .lineLimit(1)
        }
        .padding(.leading, 2)
        .help(details)
    }

    private var summary: String {
        var parts: [String] = []
        if let contextTokens = metrics.contextTokens {
            parts.append(metrics.limitTokens.map { "\(compact(contextTokens)) / \(compact($0))" } ?? compact(contextTokens))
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
                .stroke(fraction > 0.8 ? Theme.attentionFill : Theme.textSubtle, style: StrokeStyle(lineWidth: 2.5))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: 13, height: 13)
    }
}
