import RushDinoCore
import SwiftUI

/// Sidebar: the single chat, quick destinations, workspace sections, and a
/// connection footer.
struct SidebarView: View {
    @Bindable var store: AppStore

    private var selection: Binding<Selection?> {
        Binding(
            get: { store.selection },
            set: { newValue in
                switch newValue {
                case .workspace(let destination): store.loadDestination(destination)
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
}
