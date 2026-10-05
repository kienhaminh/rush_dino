import AppKit

@MainActor
final class ScrollerAppearance: NSObject {
    private var observing = false

    func start() {
        guard !observing else { return }
        observing = true
        NotificationCenter.default.addObserver(self, selector: #selector(windowUpdated), name: NSWindow.didUpdateNotification, object: nil)
        for window in NSApp.windows { apply(to: window) }
    }

    func stop() {
        NotificationCenter.default.removeObserver(self)
        observing = false
    }

    deinit { NotificationCenter.default.removeObserver(self) }

    @objc private func windowUpdated(_ notification: Notification) {
        guard let window = notification.object as? NSWindow else { return }
        apply(to: window)
    }

    private func apply(to window: NSWindow) {
        guard !(window is NSSavePanel), !(window is NSColorPanel), !(window is NSFontPanel),
              let content = window.contentView else { return }
        SubtleScroller.apply(to: content)
    }
}
