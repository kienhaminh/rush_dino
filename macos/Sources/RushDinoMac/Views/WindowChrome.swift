import AppKit
import SwiftUI

@MainActor
final class WorkspaceWindow: NSWindow {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    override func performClose(_ sender: Any?) {
        guard attachedSheet == nil, delegate?.windowShouldClose?(self) != false else { return }
        close()
    }

    override func performZoom(_ sender: Any?) { zoom(sender) }

    convenience init(store: AppStore) {
        self.init(content: WorkspaceContent(store: store))
        setFrameAutosaveName("RushDinoWorkspace")
        if !setFrameUsingName("RushDinoWorkspace") { center() }
    }

    init(content: some View) {
        let size = NSSize(width: 1180, height: 780)
        super.init(contentRect: NSRect(origin: .zero, size: size), styleMask: [.closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        title = "RushDino"
        minSize = NSSize(width: 900, height: 620)
        isReleasedWhenClosed = false
        setAccessibilitySubrole(.standardWindow)
        let host = NSHostingView(rootView: content)
        host.safeAreaRegions = []
        contentView = host
        center()
    }
}

private struct WorkspaceContent: View {
    @Bindable var store: AppStore
    @AppStorage(Appearance.storageKey) private var appearance: Appearance = .system

    var body: some View {
        RootView(store: store)
            .frame(minWidth: 900, minHeight: 620)
            .onChange(of: appearance, initial: true) { appearance.apply() }
            .task { await store.boot() }
    }
}

struct WindowConfigurator: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { ConfiguringView() }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class ConfiguringView: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            window.backgroundColor = .clear
            window.isOpaque = false
            window.hasShadow = true
            window.isMovableByWindowBackground = true
            window.collectionBehavior.insert(.fullScreenPrimary)
        }
    }
}

struct WindowControls: NSViewRepresentable {
    func makeNSView(context: Context) -> ControlsView { ControlsView() }
    func updateNSView(_ view: ControlsView, context: Context) {}

    final class ControlsView: NSView {
        override var mouseDownCanMoveWindow: Bool { false }

        override init(frame: NSRect) {
            super.init(frame: frame)
            let controls: [(NSWindow.ButtonType, Selector)] = [
                (.closeButton, #selector(closeWindow)),
                (.miniaturizeButton, #selector(minimizeWindow)),
                (.zoomButton, #selector(zoomWindow)),
            ]
            for (index, control) in controls.enumerated() {
                guard let button = NSWindow.standardWindowButton(control.0, for: [.titled, .closable, .miniaturizable, .resizable]) else { continue }
                let size = button.bounds.size
                button.frame = NSRect(x: index * 20, y: 0, width: 12, height: 12)
                button.bounds.size = size
                button.target = self
                button.action = control.1
                button.identifier = NSUserInterfaceItemIdentifier("window-control-\(index)")
                addSubview(button)
            }
        }

        required init?(coder: NSCoder) { nil }

        @objc private func closeWindow() { window?.performClose(nil) }
        @objc private func minimizeWindow() { window?.miniaturize(nil) }
        @objc private func zoomWindow() {
            if NSApp.currentEvent?.modifierFlags.contains(.option) == true {
                window?.performZoom(nil)
            } else {
                window?.toggleFullScreen(nil)
            }
        }
    }
}

struct WindowNavigationButtonStyle: ButtonStyle {
    var isSelected = false

    func makeBody(configuration: Configuration) -> some View {
        NavigationButton(configuration: configuration, isSelected: isSelected)
    }

    private struct NavigationButton: View {
        let configuration: Configuration
        let isSelected: Bool
        @State private var hovering = false
        @Environment(\.isFocused) private var focused
        @Environment(\.isEnabled) private var isEnabled
        @Environment(\.controlPreview) private var preview
        @Environment(\.accessibilityReduceMotion) private var reduceMotion

        var body: some View {
            let hovered = isEnabled && (hovering || preview == .hover)
            let pressed = isEnabled && (configuration.isPressed || preview == .pressed)
            configuration.label
                .foregroundStyle(hovered || pressed || isSelected ? Theme.text : Theme.icon)
                .frame(width: 26, height: 26)
                .background(configuration.quietFace(hovered: hovered, pressed: pressed), in: RoundedRectangle(cornerRadius: 7))
                .focusRing(focused || preview == .focused, radius: 7)
                .opacity(isEnabled ? 1 : 0.45)
                .contentShape(RoundedRectangle(cornerRadius: 7))
                .onHover { hovering = $0 }
                .animation(controlMotion(reduceMotion), value: hovered)
        }
    }
}
