import AppKit
import SwiftUI

/// The menu under the menu-bar dino: live status, then shortcuts.
/// The shortcuts work while the menu is open.
struct MenuBarContent: View {
    @Bindable var store: AppStore
    var showWindow: () -> Void = { NSApp.activate(ignoringOtherApps: true) }

    var body: some View {
        let summary = store.menuBarSummary
        Text(summary.server)
        if let agents = summary.agents {
            Button(agents) { open { store.loadDestination(.agents) } }
        }
        if let mainChat = summary.mainChat {
            Text(mainChat)
        }
        if let background = summary.backgroundWork {
            Button(background) { open { store.openBackgroundWork() } }
        }
        if let questions = summary.questions {
            Button(questions) { open { store.openMainChat() } }
        }
        if let usage = summary.usage {
            Button(usage) { open { store.openSettings(.metrics) } }
        }
        Divider()
        Button("Open RushDino") { showWindow() }
            .keyboardShortcut("o")
        Button("New Chat") {
            open {
                if !store.showsChat { store.openMainChat() }
                if store.canStartNewChat { store.confirmingNewChat = true }
            }
        }
        .keyboardShortcut("n")
        .disabled(!store.booted)
        Button("Search…") { open { store.loadDestination(.search) } }
            .keyboardShortcut("k")
            .disabled(!store.booted)
        Button("Background Work") { open { store.openBackgroundWork() } }
            .keyboardShortcut("b")
            .disabled(!store.booted)
        Button("Settings…") { open { store.openSettings() } }
            .keyboardShortcut(",")
        Divider()
        Button("Quit RushDino") { NSApp.terminate(nil) }
            .keyboardShortcut("q")
    }

    private func open(_ action: () -> Void) {
        showWindow()
        action()
    }
}
