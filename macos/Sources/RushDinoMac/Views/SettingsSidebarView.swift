import SwiftUI

/// Replaces the workspace sidebar while Settings is open: a Back row, then the
/// settings pages in three groups.
struct SettingsSidebarView: View {
    @Bindable var store: AppStore

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                NavRow(symbol: "arrow.left", title: "Back to workspace", selected: false) {
                    store.closeSettings()
                }
                .help("Back to workspace")
                ForEach(SettingsSection.Group.allCases, id: \.self) { group in
                    SidebarLabel(group.rawValue)
                    ForEach(group.sections) { section in
                        NavRow(symbol: section.symbol, title: section.title, selected: store.settingsSection == section) {
                            store.settingsSection = section
                        }
                    }
                }
            }
            .padding(.horizontal, 10)
        }
        .scrollIndicators(.never)
        .padding(.top, RootView.titleBarHeight)
        .background(Theme.chrome)
    }
}
