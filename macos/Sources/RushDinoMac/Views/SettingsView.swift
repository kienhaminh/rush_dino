import RushDinoCore
import SwiftUI

/// Settings screen: runtime status plus JSON panes for models, channels,
/// and privacy. Data is fetched from the server each time the screen opens.
struct SettingsView: View {
    @Bindable var store: AppStore

    var body: some View {
        let settings = store.settings
        VStack(alignment: .leading, spacing: 12) {
            PageTitle(text: "Settings")
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    section("General") {
                        row("Status", store.booted && store.error == nil ? "Connected" : "Starting")
                        row("Provider", store.provider ?? "Unavailable")
                    }
                    section("Models") { pane(settings?.profiles) }
                    section("Channels") { pane(settings?.channels) }
                    section("Privacy") { pane(settings?.config?["security"]) }
                }
                .frame(maxWidth: 720, alignment: .leading)
                .padding(.bottom, 16)
            }
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Eyebrow(text: title)
            content()
        }
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label).font(.system(size: Theme.secondary))
            Spacer()
            Text(value).font(.system(size: Theme.secondary)).foregroundStyle(Theme.ash)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .card()
    }

    private func pane(_ value: JSONValue?) -> some View {
        Text(value?.pretty ?? "Unavailable")
            .font(.system(size: Theme.micro, design: .monospaced))
            .foregroundStyle(Theme.ash)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .card(fill: Theme.muted)
    }
}
