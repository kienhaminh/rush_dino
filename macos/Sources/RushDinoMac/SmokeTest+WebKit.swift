import AppKit
import Foundation
import RushDinoCore
import WebKit

/// Polls `predicate` until it holds, or throws `failure` after `timeout`;
/// throws `CancellationError` when the smoke is cancelled.
@MainActor
func smokeWait(_ failure: String, timeout: TimeInterval, until predicate: @MainActor () async -> Bool) async throws {
    guard await smokeSettle(timeout: timeout, until: predicate) else {
        try Task.checkCancellation()
        throw APIError(message: failure)
    }
}

/// Polls `predicate` for up to `timeout` and reports whether it held; for
/// waits whose outcome a check reports. Stops early when cancelled.
@MainActor
func smokeSettle(timeout: TimeInterval, until predicate: @MainActor () async -> Bool) async -> Bool {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline, !Task.isCancelled {
        if await predicate() { return true }
        try? await Task.sleep(for: .milliseconds(20))
    }
    guard !Task.isCancelled else { return false }
    return await predicate()
}

/// The first WKWebView in `view`'s subtree.
@MainActor
func smokeFindWebView(in view: NSView?) -> WKWebView? {
    smokeFind(WKWebView.self, in: view)
}

/// The first view of `type` in `view`'s subtree.
@MainActor
func smokeFind<View: NSView>(_ type: View.Type, in view: NSView?) -> View? {
    guard let view else { return nil }
    if let match = view as? View { return match }
    for child in view.subviews {
        if let match = smokeFind(type, in: child) { return match }
    }
    return nil
}

/// Every WKWebView in `view`'s subtree.
@MainActor
func smokeWebViews(in view: NSView?) -> [WKWebView] {
    guard let view else { return [] }
    if let webView = view as? WKWebView { return [webView] }
    return view.subviews.flatMap { smokeWebViews(in: $0) }
}
