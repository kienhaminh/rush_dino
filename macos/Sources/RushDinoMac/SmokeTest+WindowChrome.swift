import AppKit
import RushDinoCore
import SwiftUI

@MainActor
private final class FullScreenTransitions {
    var entered = false
    var exited = false
}

@MainActor
func windowChromeRoundTrip() async throws {
    guard let directory = ProcessInfo.processInfo.environment["RUSHDINO_WINDOW_CHROME_ARTIFACT_DIR"] else { return }
    let output = URL(fileURLWithPath: directory, isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    let store = AppStore()
    store.launching = false
    store.booted = true
    store.composerText = "MAIN_DRAFT_UNCHANGED"
    let window = WorkspaceWindow(content: RootView(store: store))
    defer { window.close(); store.shutdown() }
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)

    func waitFor(_ phase: String, _ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(10)
        while !condition() {
            guard Date() < deadline else { throw APIError(message: "window chrome: \(phase) timed out; key=\(window.isKeyWindow) main=\(window.isMainWindow) minimized=\(window.isMiniaturized) style=\(window.styleMask)") }
            try await Task.sleep(for: .milliseconds(20))
        }
    }
    func control(_ index: Int) throws -> NSButton {
        func find(_ view: NSView) -> NSButton? {
            if let button = view as? NSButton, button.identifier?.rawValue == "window-control-\(index)" { return button }
            return view.subviews.lazy.compactMap(find).first
        }
        guard let view = window.contentView, let button = find(view) else {
            throw APIError(message: "window chrome: native control \(index) missing")
        }
        return button
    }

    try await waitFor("key window") { window.isKeyWindow && window.isMainWindow }
    try await waitFor("initial composer focus") { (window.firstResponder as? NSTextView)?.isFieldEditor == false }
    for cycle in 0..<10 {
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        try await waitFor("key window cycle \(cycle)") { window.isKeyWindow }
        store.searchVisible = true
        try await waitFor("Search focus cycle \(cycle)") { (window.firstResponder as? NSTextView)?.isFieldEditor == true }
        guard let field = window.firstResponder as? NSTextView else { throw APIError(message: "window chrome: Search has no editor") }
        field.selectAll(nil)
        field.insertText("SEARCH_QUERY", replacementRange: NSRange(location: NSNotFound, length: 0))
        guard field.string == "SEARCH_QUERY", store.composerText == "MAIN_DRAFT_UNCHANGED" else {
            throw APIError(message: "window chrome: Search input changed the Main draft")
        }
        store.searchVisible = false
        try await waitFor("composer focus cycle \(cycle)") { (window.firstResponder as? NSTextView)?.isFieldEditor == false }
    }

    window.setContentSize(NSSize(width: 1000, height: 700))
    guard window.contentView?.bounds.size == NSSize(width: 1000, height: 700) else {
        throw APIError(message: "window chrome: resize failed")
    }
    let unzoomedFrame = window.frame
    window.performZoom(nil)
    guard window.frame != unzoomedFrame else { throw APIError(message: "window chrome: zoom failed") }
    window.performZoom(nil)
    guard window.frame == unzoomedFrame else { throw APIError(message: "window chrome: zoom did not restore geometry") }
    let transitions = FullScreenTransitions()
    let entered = NotificationCenter.default.addObserver(forName: NSWindow.didEnterFullScreenNotification, object: window, queue: .main) { _ in
        MainActor.assumeIsolated { transitions.entered = true }
    }
    let exited = NotificationCenter.default.addObserver(forName: NSWindow.didExitFullScreenNotification, object: window, queue: .main) { _ in
        MainActor.assumeIsolated { transitions.exited = true }
    }
    defer {
        NotificationCenter.default.removeObserver(entered)
        NotificationCenter.default.removeObserver(exited)
    }
    try control(2).performClick(nil)
    try await waitFor("enter fullscreen") { transitions.entered && window.styleMask.contains(.fullScreen) }
    try control(2).performClick(nil)
    try await waitFor("exit fullscreen") { transitions.exited && !window.styleMask.contains(.fullScreen) && window.isVisible }
    try control(1).performClick(nil)
    try await waitFor("minimize") { window.isMiniaturized }
    window.deminiaturize(nil)
    window.makeKeyAndOrderFront(nil)
    try await waitFor("restore minimized window") { !window.isMiniaturized && window.isKeyWindow }
    try control(0).performClick(nil)
    guard !window.isVisible else { throw APIError(message: "window chrome: close failed") }

    let schemes: [(name: String, colorScheme: ColorScheme, appearance: NSAppearance.Name)] = [
        ("dark", .dark, .darkAqua), ("light", .light, .aqua),
    ]
    for scheme in schemes {
        for collapsed in [false, true] {
            store.sidebarVisible = !collapsed
            try snapshot(RootView(store: store).environment(\.colorScheme, scheme.colorScheme),
                         appearance: scheme.appearance, size: NSSize(width: 1180, height: 780),
                         to: output.appendingPathComponent("chrome-\(scheme.name)-\(collapsed ? "collapsed" : "expanded").png"))
        }
        try snapshot(ControlsGallery().environment(\.colorScheme, scheme.colorScheme),
                     appearance: scheme.appearance, size: nil,
                     to: output.appendingPathComponent("icon-controls-\(scheme.name).png"))
        try snapshot(RootView(store: store).environment(\.colorScheme, scheme.colorScheme).environment(\.controlPreview, .hover),
                     appearance: scheme.appearance, size: NSSize(width: 1180, height: 780),
                     to: output.appendingPathComponent("chrome-\(scheme.name)-hover.png"))
        store.searchVisible = true
        try snapshot(RootView(store: store).environment(\.colorScheme, scheme.colorScheme).environment(\.controlPreview, .hover),
                     appearance: scheme.appearance, size: NSSize(width: 1180, height: 780),
                     to: output.appendingPathComponent("search-\(scheme.name)-hover.png"))
        store.searchVisible = false
        try snapshot(NewProjectSheet(store: store, isPresented: .constant(true))
                        .environment(\.colorScheme, scheme.colorScheme).environment(\.controlPreview, .hover),
                     appearance: scheme.appearance, size: nil,
                     to: output.appendingPathComponent("new-project-\(scheme.name)-hover.png"))
    }
    let evidence: [String: Any] = [
        "keyboardFocus": true, "searchFocusCycles": 10, "searchPreservedMainDraft": true, "resize": true, "zoomRoundTrip": true,
        "fullscreenRoundTrip": true, "minimizeRoundTrip": true, "close": true,
        "mockGeometry": ["windowRadius": 16, "panelRadius": 16, "trafficLightDiameter": 12,
                         "trafficLightCenterY": 22, "expandedToggleCenterX": 209,
                         "collapsedToggleCenterX": 101, "collapsedSearchCenterX": 133],
        "replay": "RUSHDINO_WINDOW_CHROME_ARTIFACT_DIR=\"$PWD/dist/window-chrome\" RUSHDINO_SKIP_RUST=1 ./scripts/build-and-run.sh smoke",
    ]
    try JSONSerialization.data(withJSONObject: evidence, options: [.prettyPrinted, .sortedKeys])
        .write(to: output.appendingPathComponent("verification.json"))
    print("smoke: native window focus, Search input, resize, fullscreen, minimize and close passed; artifacts \(directory)")
}
