import AppKit
import Combine
import Foundation
import SwiftUI

#if DEBUG
/// Listens for code injection events from InjectionIII or InjectionNext.
@MainActor
public final class InjectionObserver: ObservableObject {
    public static let shared = InjectionObserver()

    private var cancellable: AnyCancellable?

    private init() {
        cancellable = NotificationCenter.default
            .publisher(for: Notification.Name("INJECTION_BUNDLE_NOTIFICATION"))
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.objectWillChange.send()
            }
    }
}

/// Property wrapper to place inside any SwiftUI View to trigger re-renders on code injection:
/// ```swift
/// struct MyView: View {
///     @ObserveInjection var inject
///     var body: some View { ... }
/// }
/// ```
@propertyWrapper
public struct ObserveInjection: DynamicProperty {
    @ObservedObject private var observer = InjectionObserver.shared

    public init() {}

    public var wrappedValue: InjectionObserver {
        observer
    }
}

/// SwiftUI ViewModifier that triggers view re-evaluations when code is injected.
public struct HotReloadModifier: ViewModifier {
    @ObservedObject private var observer = InjectionObserver.shared
    @State private var reloadToken = UUID()

    public func body(content: Content) -> some View {
        content
            .id(reloadToken)
            .onReceive(NotificationCenter.default.publisher(for: Notification.Name("INJECTION_BUNDLE_NOTIFICATION"))) { _ in
                reloadToken = UUID()
            }
    }
}

public extension View {
    /// Enables hot reloading on this view when running with InjectionIII.
    func enableHotReload() -> some View {
        modifier(HotReloadModifier())
    }

    /// Alias compatible with Krzysztof Zabłocki's Inject library.
    func enableInjection() -> some View {
        modifier(HotReloadModifier())
    }
}

public enum HotReload {
    /// Loads the InjectionIII macOS bundle if available on this system.
    @MainActor
    public static func loadInjectionBundle() {
        let fm = FileManager.default

        // 1. Detect from any running InjectionIII / InjectionNext instance (even with App Translocation)
        for app in NSWorkspace.shared.runningApplications {
            let bundleId = app.bundleIdentifier ?? ""
            let appName = app.localizedName ?? ""
            if bundleId.localizedCaseInsensitiveContains("injection") || appName.localizedCaseInsensitiveContains("injection") {
                if let bundleURL = app.bundleURL {
                    if loadFromAppBundle(bundleURL, fm: fm) { return }
                }
            }
        }

        // 2. Query LaunchServices for installed apps
        for bundleId in ["com.johnholdsworth.InjectionIII", "com.johnholdsworth.InjectionNext"] {
            if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleId) {
                if loadFromAppBundle(url, fm: fm) { return }
            }
        }

        // 3. Candidate app locations on disk
        let home = NSHomeDirectory()
        let candidateApps = [
            "\(home)/Downloads/InjectionIII.app",
            "/Applications/InjectionIII.app",
            "\(home)/Applications/InjectionIII.app",
            "\(home)/Downloads/InjectionNext.app",
            "/Applications/InjectionNext.app",
            "\(home)/Applications/InjectionNext.app",
        ]
        for appPath in candidateApps {
            let url = URL(fileURLWithPath: appPath)
            if loadFromAppBundle(url, fm: fm) { return }
        }

        print("ℹ️ HotReload: InjectionIII bundle not found.")
    }

    private static func loadFromAppBundle(_ appURL: URL, fm: FileManager) -> Bool {
        let resourcesURL = appURL.appendingPathComponent("Contents/Resources")
        let injectionBundleURL = resourcesURL.appendingPathComponent("macOSInjection.bundle")
        guard fm.fileExists(atPath: injectionBundleURL.path) else { return false }

        if let bundle = Bundle(url: injectionBundleURL), bundle.load() {
            print("💉 HotReload: Loaded InjectionIII bundle from \(injectionBundleURL.path)")
            let swiftUIBundleURL = resourcesURL.appendingPathComponent("macOSSwiftUISupport.bundle")
            if fm.fileExists(atPath: swiftUIBundleURL.path) {
                if let sBundle = Bundle(url: swiftUIBundleURL), sBundle.load() {
                    print("💉 HotReload: Loaded SwiftUI support bundle from \(swiftUIBundleURL.path)")
                }
            }
            return true
        }
        return false
    }
}
#else
@propertyWrapper
public struct ObserveInjection {
    public init() {}
    public var wrappedValue: Void { () }
}

public extension View {
    @inlinable
    func enableHotReload() -> some View {
        self
    }

    @inlinable
    func enableInjection() -> some View {
        self
    }
}

public enum HotReload {
    @inlinable
    public static func loadInjectionBundle() {}
}
#endif
