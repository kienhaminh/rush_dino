import AppKit
import SwiftUI

@main
struct RushDinoApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @AppStorage(Appearance.storageKey) private var appearance: Appearance = .system

    init() {
        UserDefaults.standard.register(defaults: ["NSInitialToolTipDelay": 400])
        #if DEBUG
        if let output = ProcessInfo.processInfo.environment["RUSHDINO_ANIMATION_ARTIFACT"] {
            runAnimationBenchmark(output: output)
        }
        if CommandLine.arguments.contains("--chat-preview") || ProcessInfo.processInfo.environment["RUSHDINO_CHAT_PREVIEW"] == "1" {
            runChatFidelityPreview()
        }
        #endif
        if CommandLine.arguments.contains("--smoke") {
            SmokeTest.runAndExit()
        }
    }

    var body: some Scene {
        WindowGroup {
            RootView(store: appDelegate.store)
                .frame(minWidth: 900, minHeight: 620)
                .onChange(of: appearance, initial: true) { appearance.apply() }
                .task { await appDelegate.store.boot() }
        }
        .defaultSize(width: 1180, height: 780)
        .commands {
            CommandGroup(before: .sidebar) {
                Button("Telegram Channel…") { appDelegate.store.openTelegramChannel() }
                Button("Search…") { appDelegate.store.loadDestination(.search) }
                    .keyboardShortcut("k")
                Button("Toggle Sidebar") { appDelegate.store.sidebarVisible.toggle() }
                    .keyboardShortcut("s", modifiers: [.command, .control])
                Button("Toggle Right Sidebar") { appDelegate.store.toggleRightSidebar() }
                    .keyboardShortcut("0", modifiers: [.command, .option])
                    .disabled(appDelegate.store.isShowingSettings)
            }
            // One operator window with one chat; "new" clears that chat.
            CommandGroup(replacing: .newItem) {
                Button("New Chat") {
                    let store = appDelegate.store
                    if store.isShowingSettings { store.closeSettings() }
                    store.revealMainChat()
                    if store.canStartNewChat { store.confirmingNewChat = true }
                }
                .keyboardShortcut("n")
            }
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { appDelegate.store.openSettings() }
                    .keyboardShortcut(",")
            }
        }
        MenuBarExtra {
            MenuBarContent(store: appDelegate.store)
        } label: {
            if appDelegate.store.killSwitchEngaged {
                Label("RushDino, kill switch enabled", icon: .power)
                    .labelStyle(.iconOnly)
            } else {
                Image(nsImage: MenuBarIcon.image)
                    .accessibilityLabel("RushDino")
            }
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let store = AppStore()
    private var signalSources: [DispatchSourceSignal] = []

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Launched as a bare executable (swift run), become a regular app.
        NSApp.setActivationPolicy(.regular)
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

    func applicationWillTerminate(_ notification: Notification) {
        store.shutdown()
    }
}
