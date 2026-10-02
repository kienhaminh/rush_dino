import SwiftUI

/// Replaces the workspace sidebar while Settings is open: a Back row, then the
/// settings pages in three groups.
struct SettingsSidebarView: View {
    @Bindable var store: AppStore

    var body: some View {
        List {
            Section {
                SidebarRow(selected: false) {
                    store.closeSettings()
                } label: {
                    Label("Back to workspace", systemImage: "arrow.left")
                }
                .help("Back to workspace")
            }
            ForEach(SettingsSection.Group.allCases, id: \.self) { group in
                Section(group.rawValue) {
                    ForEach(group.sections) { section in
                        SidebarRow(selected: store.settingsSection == section) {
                            store.settingsSection = section
                        } label: {
                            Label(section.title, systemImage: section.symbol)
                        }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .background(Theme.surface)
        .safeAreaInset(edge: .top, spacing: 0) {
            Color.clear.frame(height: RootView.titleBarHeight)
        }
    }
}
