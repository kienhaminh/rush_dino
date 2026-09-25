import SwiftUI

/// Composer: the console field where the operator talks to the agent.
/// Return inserts a newline; ⌘↩ sends.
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

                Button {
                    store.sendMessage()
                    focused.wrappedValue = true
                } label: {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 12, weight: .bold))
                        .frame(width: 24, height: 24)
                        .background(canSend ? Theme.moss : Theme.ridge, in: RoundedRectangle(cornerRadius: 6))
                        .foregroundStyle(canSend ? Theme.ink : Theme.ash)
                }
                .buttonStyle(.plain)
                .disabled(!canSend)
                .keyboardShortcut(.return, modifiers: .command)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(Theme.muted, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.ridge))

            Meta(text: "⌘↩ send").opacity(canSend ? 1 : 0)
                .padding(.trailing, 4)
        }
        .frame(maxWidth: Theme.column)
        .frame(maxWidth: .infinity)
        .onAppear { focused.wrappedValue = true }
    }
}
