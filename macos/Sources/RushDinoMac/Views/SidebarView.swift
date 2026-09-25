import RushDinoCore
import SwiftUI

/// Sidebar: the desktop chat, workspace sections, and a pinned Settings row.
struct SidebarView: View {
    @Bindable var store: AppStore

    private static let chatTag = Selection.conversation(AppStore.defaultDesktopConversationID)

    private var selection: Binding<Selection?> {
        Binding(
            get: {
                switch store.selection {
                case .workspace(.chat), .conversation: Self.chatTag
                default: store.selection
                }
            },
            set: { newValue in
                switch newValue {
                case .workspace(let destination): store.loadDestination(destination)
                case .conversation: store.selectConversation(id: AppStore.defaultDesktopConversationID)
                case .settings: store.openSettings()
                case nil: break
                }
            }
        )
    }

    var body: some View {
        List(selection: selection) {
            Section {
                Label {
                    HStack {
                        Text(Destination.chat.title)
                        Spacer(minLength: 4)
                        if let count = store.conversationActivityCount[AppStore.defaultDesktopConversationID],
                           count > 0 {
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
                    Image(systemName: Destination.chat.symbol)
                }
                .tag(Self.chatTag)
                ForEach(Destination.sections, id: \.self) { destination in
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

    /// Pinned Settings row, styled like a list row and highlighted while open.
    private var footer: some View {
        VStack(spacing: 0) {
            Rectangle().fill(Theme.ridge).frame(height: 1)
            SettingsRow(selected: store.selection == .settings) { store.openSettings() }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
        }
        .background(Theme.panel)
    }
}

private struct SettingsRow: View {
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Label("Settings", systemImage: "gearshape")
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8)
                .frame(height: 28)
                .contentShape(Rectangle())
                .background(
                    selected ? Theme.ridge : hovering ? Theme.muted : .clear,
                    in: RoundedRectangle(cornerRadius: 6)
                )
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .help("Settings (⌘,)")
    }
}
