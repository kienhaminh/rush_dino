import AppKit
import SwiftUI

@main
struct RushDinoApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    init() {
        UserDefaults.standard.register(defaults: ["NSInitialToolTipDelay": 400])
        if CommandLine.arguments.contains("--smoke") {
            SmokeTest.runAndExit()
        }
    }

    var body: some Scene {
        MenuBarExtra {
            MenuBarContent(store: appDelegate.store)
        } label: {
            if appDelegate.store.killSwitchEngaged {
                Image(systemName: "poweroff")
                    .accessibilityLabel("RushDino, kill switch enabled")
            } else {
                Image(nsImage: MenuBarIcon.image)
                    .accessibilityLabel("RushDino")
            }
        }
        .commands {
            CommandGroup(before: .sidebar) {
                Button("Telegram Channel…") { appDelegate.store.openTelegramChannel() }
                Button("Search…") { appDelegate.store.loadDestination(.search) }
                    .keyboardShortcut("k")
                Button("Toggle Sidebar") { appDelegate.store.sidebarVisible.toggle() }
                    .keyboardShortcut("s", modifiers: [.command, .control])
                // One shortcut for the current screen's right-hand panel.
                Button(appDelegate.store.showsChat ? "Toggle Dino Settings" : "Toggle Floating Chat") {
                    let store = appDelegate.store
                    if store.showsChat { store.dinoPanelVisible.toggle() } else { store.toggleDock() }
                }
                .keyboardShortcut("0", modifiers: [.command, .option])
            }
            // One operator window with one chat; "new" clears that chat.
            CommandGroup(replacing: .newItem) {
                Button("New Chat") {
                    let store = appDelegate.store
                    if !store.showsChat { store.openMainChat() }
                    if store.canStartNewChat { store.confirmingNewChat = true }
                }
                .keyboardShortcut("n")
            }
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { appDelegate.store.openSettings() }
                    .keyboardShortcut(",")
            }
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let store = AppStore()
    private var signalSources: [DispatchSourceSignal] = []
    private var workspaceWindow: WorkspaceWindow?
    private let scrollerAppearance = ScrollerAppearance()

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Launched as a bare executable (swift run), become a regular app.
        NSApp.setActivationPolicy(.regular)
        scrollerAppearance.start()
        let window = WorkspaceWindow(store: store)
        workspaceWindow = window
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        stopBackendOnSignals()
        #if DEBUG
        HotReload.loadInjectionBundle()
        #endif
    }

    /// SIGTERM/SIGINT skip `applicationWillTerminate`; stop the owned server
    /// first so it is never orphaned.
    private func stopBackendOnSignals() {
        for signalNumber in [SIGTERM, SIGINT] {
            signal(signalNumber, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .main)
            source.setEventHandler { [weak self] in
                self?.store.shutdown()
                exit(0)
            }
            source.resume()
            signalSources.append(source)
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        workspaceWindow?.deminiaturize(nil)
        workspaceWindow?.makeKeyAndOrderFront(nil)
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        scrollerAppearance.stop()
        store.shutdown()
    }
}
