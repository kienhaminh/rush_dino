import Foundation
import ServiceManagement

/// Registers the app to start when the user signs in.
enum LoginItem {
    /// `SMAppService` needs an app bundle; a bare `swift run` has none.
    static var isAvailable: Bool { Bundle.main.bundleIdentifier != nil }
    static var isEnabled: Bool { isAvailable && SMAppService.mainApp.status == .enabled }
    /// Registered, but the user still has to allow it in System Settings → Login Items.
    static var needsApproval: Bool { isAvailable && SMAppService.mainApp.status == .requiresApproval }

    static func set(_ enabled: Bool) throws {
        if enabled {
            try SMAppService.mainApp.register()
        } else {
            try SMAppService.mainApp.unregister()
        }
    }
}
