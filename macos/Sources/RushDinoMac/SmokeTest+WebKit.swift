import AppKit
import Foundation
import RushDinoCore
import WebKit

/// Polls `predicate` until it holds, or throws `failure` after `timeout`.
@MainActor
func smokeWait(_ failure: String, timeout: TimeInterval, until predicate: @MainActor () async -> Bool) async throws {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if await predicate() { return }
        try await Task.sleep(for: .milliseconds(20))
    }
    throw APIError(message: failure)
}

/// The first WKWebView in `view`'s subtree.
@MainActor
func smokeFindWebView(in view: NSView?) -> WKWebView? {
    guard let view else { return nil }
    if let webView = view as? WKWebView { return webView }
    for child in view.subviews {
        if let webView = smokeFindWebView(in: child) { return webView }
    }
    return nil
}
