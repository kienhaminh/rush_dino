import SwiftUI
import WebKit

struct DictationPeerView: NSViewRepresentable {
    let controller: DictationController

    func makeNSView(context: Context) -> WKWebView {
        controller.mountPeerView() ?? WKWebView(frame: .zero)
    }

    func updateNSView(_ nsView: WKWebView, context: Context) {}
}
