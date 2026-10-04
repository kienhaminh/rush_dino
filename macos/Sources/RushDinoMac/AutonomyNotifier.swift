import Foundation
import RushDinoCore
import UserNotifications

/// Posts autonomy alerts as macOS notifications, also while the app is frontmost.
final class AutonomyNotifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    static let enabledKey = "notificationsEnabled"
    /// The Settings switch; alerts are on until the user turns them off.
    static var isEnabled: Bool { UserDefaults.standard.object(forKey: enabledKey) as? Bool ?? true }

    private var authorized: Bool?

    /// `UNUserNotificationCenter` traps without a bundle (bare `swift run`).
    private var center: UNUserNotificationCenter? {
        Bundle.main.bundleIdentifier == nil ? nil : UNUserNotificationCenter.current()
    }

    @MainActor func post(_ alert: AutonomyAlert) {
        guard Self.isEnabled, let center else { return }
        center.delegate = self
        Task {
            if authorized == nil {
                authorized = (try? await center.requestAuthorization(options: [.alert, .sound])) ?? false
            }
            guard authorized == true else { return }
            let content = UNMutableNotificationContent()
            content.title = alert.title
            content.body = alert.body
            content.sound = .default
            try? await center.add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .sound]
    }
}
