import Foundation
import RushDinoCore
import UserNotifications

/// Posts autonomy alerts as macOS notifications, also while the app is frontmost.
final class AutonomyNotifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private let defaults: UserDefaults
    private var authorizationRequest: Task<Bool, Never>?

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        super.init()
    }

    /// `UNUserNotificationCenter` traps without a bundle (bare `swift run`).
    private var center: UNUserNotificationCenter? {
        Bundle.main.bundleIdentifier == nil ? nil : UNUserNotificationCenter.current()
    }

    @MainActor func post(_ alert: AutonomyAlert) {
        guard AppPreferences.notificationsAllowed(defaults: defaults), let center else { return }
        center.delegate = self
        Task { @MainActor [weak self] in
            guard let self,
                  await authorizationGranted(using: center),
                  AppPreferences.notificationsAllowed(defaults: defaults) else { return }
            let content = UNMutableNotificationContent()
            content.title = alert.title
            content.body = alert.body
            content.sound = .default
            let identifier = UUID().uuidString
            do {
                try await center.add(UNNotificationRequest(identifier: identifier, content: content, trigger: nil))
            } catch {
                return
            }
            guard AppPreferences.notificationsAllowed(defaults: defaults) else {
                center.removePendingNotificationRequests(withIdentifiers: [identifier])
                center.removeDeliveredNotifications(withIdentifiers: [identifier])
                return
            }
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        guard AppPreferences.notificationsAllowed(defaults: defaults) else { return [] }
        return [.banner, .sound]
    }

    @MainActor
    private func authorizationGranted(using center: UNUserNotificationCenter) async -> Bool {
        let settings = await center.notificationSettings()
        switch settings.authorizationStatus {
        case .authorized, .provisional:
            return true
        case .denied:
            return false
        case .notDetermined:
            break
        @unknown default:
            return false
        }

        let request: Task<Bool, Never>
        if let authorizationRequest {
            request = authorizationRequest
        } else {
            let authorizationRequest = Task { @MainActor in
                (try? await center.requestAuthorization(options: [.alert, .sound])) ?? false
            }
            self.authorizationRequest = authorizationRequest
            request = authorizationRequest
        }

        let granted = await request.value
        authorizationRequest = nil
        let updatedSettings = await center.notificationSettings()
        switch updatedSettings.authorizationStatus {
        case .authorized, .provisional:
            return true
        case .denied:
            return false
        case .notDetermined:
            return granted
        @unknown default:
            return false
        }
    }
}
