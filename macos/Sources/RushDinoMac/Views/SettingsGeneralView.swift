import AppKit
import SwiftUI

struct SettingsGeneralView: View {
    @Bindable var store: AppStore
    @AppStorage(Appearance.storageKey) private var appearance: Appearance = .system

    var body: some View {
        @Bindable var preferences = store.preferences
        VStack(alignment: .leading, spacing: 24) {
            SettingsGroup(title: "Server", flat: true, titleVisible: false) {
                SettingsRow(label: "Server", detail: store.settingsServerURL) {
                    VStack(alignment: .trailing, spacing: 8) {
                        StatusText(text: connectionLabel, color: connectionColor)
                        if store.settingsConnection == .disconnected {
                            Button("Retry connection") { Task { await store.retrySettingsConnection() } }
                                .buttonStyle(.secondary)
                        }
                    }
                    .disabled(store.settingsConnectionBusy)
                }
                if store.settingsConnection == .disconnected {
                    Text("RushDino could not reach the local server. Check that it is running, then retry.")
                        .font(.system(size: Theme.secondary)).foregroundStyle(Theme.textMuted)
                        .padding(.horizontal, 16)
                }
            }
            SettingsGroup(title: "Appearance", flat: true, titleVisible: false) {
                SettingsRow(label: "Appearance", detail: "Follow the Mac, or always use the light or the dark appearance.") {
                    SegmentedControl("Appearance", selection: $appearance, title: \.title).fixedSize()
                }
            }
            SettingsGroup(title: "Behavior", flat: true, titleVisible: false) {
                SettingsRow(label: "Notifications", detail: "Show a macOS alert when an automation or an agent needs your decision, also while RushDino is open.") {
                    Toggle("Notifications", isOn: $preferences.notificationsEnabled).labelsHidden()
                }
                SettingsRow(label: "Floating chat", detail: "Keep the small chat bar at the bottom right of every page except Chat.") {
                    Toggle("Floating chat", isOn: $preferences.floatingChatEnabled).labelsHidden()
                }
                SettingsRow(label: "Open at login", detail: "Start RushDino when you sign in, so the local server and the Telegram bot keep running.") {
                    Toggle("Open at login", isOn: Binding(
                        get: { preferences.loginEnabled },
                        set: { enabled in Task { await preferences.setOpenAtLogin(enabled) } }
                    ))
                    .labelsHidden().disabled(preferences.loginBusy)
                }
            }
            .toggleStyle(.switch)
            .controlSize(.small)
            if preferences.loginRequiresApproval {
                HStack {
                    Text("Allow RushDino in macOS Login Items to finish enabling Open at login.")
                    Button("Open Login Items") { preferences.openLoginSettings() }.buttonStyle(.secondary)
                }
                .font(.system(size: Theme.secondary))
            }
            if let error = preferences.loginError {
                Text(error).font(.system(size: Theme.secondary)).foregroundStyle(Theme.danger)
            }
        }
        .task {
            preferences.refreshLoginStatus()
            while !Task.isCancelled {
                await store.checkSettingsConnection()
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            preferences.refreshLoginStatus()
            Task { await store.checkSettingsConnection() }
        }
    }

    private var connectionLabel: String {
        switch store.settingsConnection {
        case .checking: "Checking…"
        case .connected: "Connected"
        case .disconnected: "Disconnected"
        }
    }

    private var connectionColor: Color {
        switch store.settingsConnection {
        case .checking: Theme.textMuted
        case .connected: Theme.success
        case .disconnected: Theme.danger
        }
    }
}
