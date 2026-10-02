import Foundation
import Observation
import ServiceManagement

@MainActor
@Observable
final class AppPreferences {
    nonisolated static let notificationsEnabledKey = "notificationsEnabled"
    nonisolated static let floatingChatEnabledKey = "floatingChatEnabled"
    nonisolated static let defaultNotificationsEnabled = true
    nonisolated static let defaultFloatingChatEnabled = true

    @ObservationIgnored private let defaults: UserDefaults

    var notificationsEnabled: Bool {
        didSet { defaults.set(notificationsEnabled, forKey: Self.notificationsEnabledKey) }
    }

    var floatingChatEnabled: Bool {
        didSet { defaults.set(floatingChatEnabled, forKey: Self.floatingChatEnabledKey) }
    }

    private(set) var loginEnabled = false
    private(set) var loginRequiresApproval = false
    private(set) var loginError: String?
    private(set) var loginBusy = false

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        notificationsEnabled = Self.notificationsAllowed(defaults: defaults)
        floatingChatEnabled = Self.storedBool(
            forKey: Self.floatingChatEnabledKey,
            defaultValue: Self.defaultFloatingChatEnabled,
            defaults: defaults
        )
        refreshLoginStatus()
    }

    nonisolated static func notificationsAllowed(defaults: UserDefaults = .standard) -> Bool {
        storedBool(
            forKey: notificationsEnabledKey,
            defaultValue: defaultNotificationsEnabled,
            defaults: defaults
        )
    }

    func refreshLoginStatus() {
        let status = SMAppService.mainApp.status
        loginEnabled = status == .enabled
        loginRequiresApproval = status == .requiresApproval
    }

    func setOpenAtLogin(_ enabled: Bool) async {
        guard !loginBusy else { return }

        let service = SMAppService.mainApp
        refreshLoginStatus()
        let currentStatus = service.status
        let shouldRegister = enabled && currentStatus != .enabled && currentStatus != .requiresApproval
        let shouldUnregister = !enabled && (currentStatus == .enabled || currentStatus == .requiresApproval)
        guard shouldRegister || shouldUnregister else { return }

        loginBusy = true
        loginError = nil
        defer { loginBusy = false }

        await Task.yield()
        refreshLoginStatus()
        let latestStatus = service.status

        do {
            if enabled {
                guard latestStatus != .enabled && latestStatus != .requiresApproval else { return }
                try service.register()
            } else {
                guard latestStatus == .enabled || latestStatus == .requiresApproval else { return }
                try await service.unregister()
            }
        } catch {
            loginError = error.localizedDescription
        }
        refreshLoginStatus()
    }

    func openLoginSettings() {
        refreshLoginStatus()
        guard loginRequiresApproval else { return }
        SMAppService.openSystemSettingsLoginItems()
    }

    nonisolated private static func storedBool(
        forKey key: String,
        defaultValue: Bool,
        defaults: UserDefaults
    ) -> Bool {
        defaults.object(forKey: key) as? Bool ?? defaultValue
    }
}
