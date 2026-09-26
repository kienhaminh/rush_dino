import Foundation
import RushDinoCore
import UserNotifications

/// Posts autonomy alerts as macOS notifications, also while the app is frontmost.
final class AutonomyNotifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private var authorized: Bool?

    /// `UNUserNotificationCenter` traps without a bundle (bare `swift run`).
    private var center: UNUserNotificationCenter? {
        Bundle.main.bundleIdentifier == nil ? nil : UNUserNotificationCenter.current()
    }

    @MainActor func post(_ alert: AutonomyAlert) {
        guard let center else { return }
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
