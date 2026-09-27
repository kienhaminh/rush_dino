import SwiftUI

/// Right-hand chat with the main agent on every screen but Chat. Same shape
/// as the Decisions panel: full window height, toggled from the toolbar.
struct MainAgentChatPanel: View {
    @Bindable var store: AppStore

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Main Agent").font(.system(size: 13, weight: .semibold))
                Spacer()
            }
            .padding(.horizontal, 16)
            .frame(height: RootView.titleBarHeight)
            .background(Theme.panel)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.ridge).frame(height: 1) }
            ChatView(store: store, compact: true)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
        }
        .background(Theme.panel)
    }
}

/// Title-bar toggle for the main-agent chat panel.
struct MainAgentChatToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.agentChatVisible.toggle()
        } label: {
            Image(systemName: "sidebar.right")
                .font(.system(size: 14))
                .foregroundStyle(Theme.ash)
        }
        .buttonStyle(.borderless)
        .help("Toggle Main Agent Chat (⌥⌘0)")
    }
}
