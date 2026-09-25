import SwiftUI

/// Composer: the console field where the operator talks to the agent.
/// Return inserts a newline; ⌘↩ sends. While a run is live the send button
/// becomes Stop (⌘.).
struct ComposerView: View {
    @Bindable var store: AppStore
    var focused: FocusState<Bool>.Binding

    private var canSend: Bool {
        !store.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.isSending && store.booted
    }

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            HStack(alignment: .bottom, spacing: 8) {
                ZStack(alignment: .topLeading) {
                    if store.composerText.isEmpty {
                        Text("Message RushDino")
                            .foregroundStyle(Theme.ash)
                            .padding(.leading, 5)
                            .allowsHitTesting(false)
                    }
                    TextEditor(text: $store.composerText)
                        .scrollContentBackground(.hidden)
                        .scrollIndicators(.never)
                        .focused(focused)
                        .frame(minHeight: 22, maxHeight: 132)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.system(size: Theme.body))

                if store.isSending {
                    // Separate button so ⌘↩ can never abort a run.
                    Button(action: store.stopRun) {
                        ComposerButtonFace(symbol: "stop.fill", fill: Theme.bone, enabled: store.canStopRun)
                    }
                    .buttonStyle(.plain)
                    .disabled(!store.canStopRun)
                    .keyboardShortcut(".", modifiers: .command)
                    .help("Stop (⌘.)")
                } else {
                    Button {
                        store.sendMessage()
                        focused.wrappedValue = true
                    } label: {
                        ComposerButtonFace(symbol: "arrow.up", fill: Theme.moss, enabled: canSend)
                    }
                    .buttonStyle(.plain)
                    .disabled(!canSend)
                    .keyboardShortcut(.return, modifiers: .command)
                    .help("Send (⌘↩)")
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(Theme.muted, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.ridge))

            Meta(text: store.isSending ? "⌘. stop" : "⌘↩ send")
                .opacity(canSend || store.canStopRun ? 1 : 0)
                .padding(.trailing, 4)
        }
        .frame(maxWidth: Theme.column)
        .frame(maxWidth: .infinity)
        .onAppear { focused.wrappedValue = true }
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
