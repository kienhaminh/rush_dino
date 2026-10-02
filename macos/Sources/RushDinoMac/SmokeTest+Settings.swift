import AppKit
import RushDinoCore
import SwiftUI

extension SmokeTest {
    @MainActor static func settingsReview(_ directory: String) async throws {
        let output = URL(fileURLWithPath: directory, isDirectory: true)
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        let suite = "RushDino.SettingsReview.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        let preferences = AppPreferences(defaults: defaults)
        guard preferences.notificationsEnabled, preferences.floatingChatEnabled else {
            throw APIError(message: "Fresh app preferences must preserve notifications and floating chat")
        }
        preferences.notificationsEnabled = false
        preferences.floatingChatEnabled = false
        let restored = AppPreferences(defaults: defaults)
        guard !restored.notificationsEnabled, !restored.floatingChatEnabled else {
            throw APIError(message: "App behavior preferences did not persist")
        }
        guard !AppPreferences.notificationsAllowed(defaults: defaults) else {
            throw APIError(message: "Notifier ignored the persisted notification opt-out")
        }
        let store = try chatFidelityStore()
        store.preferences = restored
        let draft = store.composerText
        let history = store.messages
        store.selection = .workspace(.agents)
        guard !store.showsFloatingChat else { throw APIError(message: "Disabled floating chat is still visible") }
        try snapshot(RootView(store: store), appearance: .aqua, size: NSSize(width: 1180, height: 780),
                     to: output.appendingPathComponent("floating-chat-off.png"))
        store.preferences.floatingChatEnabled = true
        guard store.showsFloatingChat, store.composerText == draft, store.messages == history else {
            throw APIError(message: "Floating chat toggle lost conversation state")
        }
        try snapshot(RootView(store: store), appearance: .aqua, size: NSSize(width: 1180, height: 780),
                     to: output.appendingPathComponent("floating-chat-on.png"))
        store.loadDestination(.metrics)
        guard store.isShowingSettings, store.settingsPage == .metrics else {
            throw APIError(message: "Metrics did not route to Settings")
        }
        store.closeSettings()
        guard store.selection == .workspace(.agents) else { throw APIError(message: "Settings lost its return destination") }

        store.selection = .settings
        store.settingsPage = .general
        store.api = APIClient(baseURL: "http://127.0.0.1:1", secretHex: String(repeating: "0", count: 64))
        await store.checkSettingsConnection()
        guard store.settingsConnection == .disconnected else { throw APIError(message: "Unreachable server appears connected") }
        try snapshot(SettingsView(store: store), appearance: .aqua, size: NSSize(width: 1180, height: 780),
                     to: output.appendingPathComponent("general-disconnected.png"))
        let backend = try await BackendProcess.start()
        defer { backend.stop() }
        store.api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
        store.error = "Unrelated chat failure"
        await store.retrySettingsConnection()
        guard store.settingsConnection == .connected else { throw APIError(message: "Retry failed to recognize the healthy server") }
        for (name, appearance, scheme) in [("light", NSAppearance.Name.aqua, ColorScheme.light), ("dark", .darkAqua, .dark)] {
            try snapshot(SettingsView(store: store).environment(\.colorScheme, scheme), appearance: appearance,
                         size: NSSize(width: 1180, height: 780), to: output.appendingPathComponent("general-\(name).png"))
        }
        store.settingsPage = .metrics
        await store.loadMetricsReport()
        try snapshot(SettingsView(store: store), appearance: .aqua, size: NSSize(width: 1180, height: 780),
                     to: output.appendingPathComponent("metrics.png"))
        backend.stop()
        while backend.isRunning { try await Task.sleep(for: .milliseconds(50)) }
        let ownedStore = AppStore()
        await ownedStore.boot()
        defer { ownedStore.shutdown() }
        guard ownedStore.booted else { throw APIError(message: "Owned server did not boot") }
        ownedStore.composerText = "Keep this draft through reconnection"
        let previousURL = ownedStore.api?.baseURL
        ownedStore.shutdown()
        for _ in 0..<30 {
            try await Task.sleep(for: .milliseconds(100))
            await ownedStore.retrySettingsConnection()
            if ownedStore.settingsConnection == .connected, ownedStore.api?.baseURL != previousURL { break }
        }
        guard ownedStore.settingsConnection == .connected, ownedStore.api?.baseURL != previousURL,
              ownedStore.composerText == "Keep this draft through reconnection" else {
            throw APIError(message: "Retry did not recover the stopped owned server and retain the draft")
        }
        let report: [String: Any] = ["preferencesPersist": true, "floatingChatRetainsDraftAndHistory": true,
                                   "metricsRoutesToSettings": true, "settingsReturnsToWorkspace": true,
                                   "disconnectedDetected": true, "retryHealthy": true, "ownedServerRestarted": true,
                                   "loginRegistration": "Read-only status check; real macOS registration is not changed by this smoke test"]
        try JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys])
            .write(to: output.appendingPathComponent("results.json"))
        print("smoke: settings behavior and screenshots \(directory)")
    }
}
