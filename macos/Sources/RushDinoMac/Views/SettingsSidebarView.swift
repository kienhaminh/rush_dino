import SwiftUI

/// Settings' side list: its pages, one flat list under the title.
struct SettingsSidebarView: View {
    @Bindable var store: AppStore

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Settings")
                    .font(.ui(Theme.headline, .medium))
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                TitleBarHosted(content: SidebarToggle(store: store)).fixedSize()
            }
            .padding(.leading, 16)
            .padding(.trailing, 10)
            .padding(.top, 8)
            .frame(height: RootView.headerHeight)
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(SettingsSection.allCases) { section in
                        NavRow(symbol: section.symbol, title: section.title, selected: store.settingsSection == section) {
                            store.settingsSection = section
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.top, 4)
            }
            .scrollIndicators(.never)
        }
        .background(Theme.canvas)
    }
}
