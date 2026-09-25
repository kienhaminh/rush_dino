import RushDinoCore
import SwiftUI

/// Sidebar: the single chat, quick destinations, workspace sections, and a
/// connection footer.
struct SidebarView: View {
    @Bindable var store: AppStore

    private var selection: Binding<Selection?> {
        Binding(
            get: {
                if case .workspace(.chat) = store.selection {
                    return .conversation(store.selectedConversationID)
                }
                return store.selection
            },
            set: { newValue in
                switch newValue {
                case .workspace(let destination): store.loadDestination(destination)
                case .conversation(let id): store.selectConversation(id: id)
                case .settings: store.openSettings()
                case nil: break
                }
            }
        )
    }

    var body: some View {
        List(selection: selection) {
            Section {
                Label(Destination.chat.title, systemImage: Destination.chat.symbol)
                    .tag(Selection.workspace(.chat))
                ForEach(Destination.quick, id: \.self) { destination in
                    Label(destination.title, systemImage: destination.symbol)
                        .tag(Selection.workspace(destination))
                }
            }
            if !store.conversations.isEmpty {
                Section("Conversations") {
                    ForEach(store.conversations) { conversation in
                        Label {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(conversation.displayTitle).lineLimit(1)
                                    Meta(text: conversation.source)
                                }
                                Spacer(minLength: 4)
                                if let count = store.conversationActivityCount[conversation.id], count > 0 {
                                    Text(count > 99 ? "99+" : String(count))
                                        .font(.caption2.weight(.semibold))
                                        .foregroundStyle(Theme.panel)
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 2)
                                        .background(Theme.moss, in: Capsule())
                                        .accessibilityLabel("\(count) new updates")
                                }
                            }
                        } icon: {
                            Image(systemName: Self.symbol(for: conversation.source))
                        }
                        .tag(Selection.conversation(conversation.id))
                    }
                }
            }
            Section("Workspace") {
                ForEach(Destination.workspace, id: \.self) { destination in
                    Label(destination.title, systemImage: destination.symbol)
                        .tag(Selection.workspace(destination))
                }
            }
        }
        .listStyle(.sidebar)
        // Flat panel color instead of the system's translucent sidebar material.
        .scrollContentBackground(.hidden)
        .background(Theme.panel)
        .safeAreaInset(edge: .top, spacing: 0) {
            // Title-bar band: traffic lights on the left, toggle on the right.
            HStack {
                Spacer()
                SidebarToggle(store: store)
            }
            .padding(.trailing, 12)
            .frame(height: RootView.titleBarHeight)
        }
        .safeAreaInset(edge: .bottom) { footer }
    }

    private var footer: some View {
        let live = store.booted && store.error == nil
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Circle()
                    .fill(live ? Theme.moss : Theme.amber)
                    .frame(width: 6, height: 6)
                Meta(text: live ? "Connected" : "Starting…")
            }
            Button {
                store.openSettings()
            } label: {
                Label("Settings", systemImage: "gearshape")
            }
            .buttonStyle(.borderless)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
    }

    private static func symbol(for source: String) -> String {
        switch source.lowercased() {
        case "desktop": "macbook"
        case "mobile": "iphone"
        case "telegram": "paperplane"
        case "discord": "bubble.left.and.bubble.right"
        case "slack": "number"
        case "legacy": "archivebox"
        default: "bubble.left"
        }
    }
}
