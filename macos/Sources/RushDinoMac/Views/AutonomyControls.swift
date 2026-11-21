import AppKit
import RushDinoCore
import SwiftUI

/// Hosts controls drawn in the title-bar band, where a click would otherwise drag the window.
struct TitleBarHosted<Content: View>: NSViewRepresentable {
    let content: Content

    func makeNSView(context: Context) -> HostingView {
        let view = HostingView(rootView: content)
        view.safeAreaRegions = []
        return view
    }

    func updateNSView(_ view: HostingView, context: Context) {
        view.rootView = content
    }

    final class HostingView: NSHostingView<Content> {
        override var mouseDownCanMoveWindow: Bool { false }
    }
}
