import AppKit
import SwiftUI

struct DockResizeHandle: NSViewRepresentable {
    @Binding var width: CGFloat
    @Binding var height: CGFloat
    let maximum: CGSize

    func makeNSView(context: Context) -> Handle { Handle() }

    func updateNSView(_ view: Handle, context: Context) {
        view.size = CGSize(width: width, height: height)
        view.resize = { start, delta in
            width = min(maximum.width, max(340, start.width - delta.width))
            height = min(maximum.height, max(260, start.height + delta.height))
        }
    }

    final class Handle: NSView {
        var size = CGSize.zero
        var resize: (CGSize, CGSize) -> Void = { _, _ in }
        private var origin = CGPoint.zero
        private var initialSize = CGSize.zero

        override var mouseDownCanMoveWindow: Bool { false }

        override func resetCursorRects() {
            addCursorRect(bounds, cursor: .crosshair)
        }

        override func mouseDown(with event: NSEvent) {
            origin = event.locationInWindow
            initialSize = size
        }

        override func mouseDragged(with event: NSEvent) {
            resize(initialSize, CGSize(width: event.locationInWindow.x - origin.x,
                                       height: event.locationInWindow.y - origin.y))
        }
    }
}
