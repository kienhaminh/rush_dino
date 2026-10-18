import RushDinoCore
import SwiftUI
import WebKit

/// Hosts one Studio revision in a WKWebView (ADR 0035). Files come from the
/// operator file route through `rushdino-studio://`, each with the revision's
/// policy, and the view shares no website data with anything else.
struct StudioFrame: NSViewRepresentable {
    let api: APIClient
    let entry: StudioAddress
    var onFailure: (String) -> Void = { _ in }

    func makeCoordinator() -> Coordinator { Coordinator(entry: entry, onFailure: onFailure) }

    func makeNSView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.setURLSchemeHandler(StudioSchemeHandler(api: api, scope: entry), forURLScheme: StudioAddress.scheme)
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        configuration.preferences.isElementFullscreenEnabled = false
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        view.allowsBackForwardNavigationGestures = false
        view.allowsLinkPreview = false
        view.load(URLRequest(url: entry.url))
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        context.coordinator.onFailure = onFailure
    }

    static func dismantleNSView(_ view: WKWebView, coordinator: Coordinator) {
        view.stopLoading()
        view.navigationDelegate = nil
        view.uiDelegate = nil
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        let entry: StudioAddress
        var onFailure: (String) -> Void

        init(entry: StudioAddress, onFailure: @escaping (String) -> Void) {
            self.entry = entry
            self.onFailure = onFailure
        }

        /// The frame only ever shows its own revision's documents.
        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
        ) {
            let address = navigationAction.request.url.flatMap(StudioAddress.init(url:))
            let allowed = navigationAction.targetFrame?.isMainFrame == true
                && address.map { $0.isSameRevision(as: entry) } == true
            decisionHandler(allowed ? .allow : .cancel)
        }

        func webView(
            _ webView: WKWebView,
            createWebViewWith configuration: WKWebViewConfiguration,
            for navigationAction: WKNavigationAction,
            windowFeatures: WKWindowFeatures
        ) -> WKWebView? { nil }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            onFailure("The studio stopped. Reopen it to start again.")
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            guard (error as NSError).code != NSURLErrorCancelled else { return }
            onFailure("The studio could not be opened.")
        }
    }
}

/// Serves `rushdino-studio://<studio>/<revision>/<path>` for one revision
/// from the signed file route; any other address gets an empty refusal.
@MainActor
final class StudioSchemeHandler: NSObject, WKURLSchemeHandler {
    private let api: APIClient
    private let scope: StudioAddress
    /// Loads in flight; a stopped task must not be answered.
    private var loads: [ObjectIdentifier: Task<Void, Never>] = [:]

    init(api: APIClient, scope: StudioAddress) {
        self.api = api
        self.scope = scope
    }

    func webView(_ webView: WKWebView, start urlSchemeTask: any WKURLSchemeTask) {
        let request = urlSchemeTask.request
        guard let url = request.url else {
            urlSchemeTask.didFailWithError(URLError(.badURL))
            return
        }
        guard ["GET", "HEAD"].contains(request.httpMethod ?? "GET"),
              let address = StudioAddress(url: url), address.isSameRevision(as: scope) else {
            Self.answer(urlSchemeTask, url: url, status: 403, body: Data(), contentType: "text/plain", policy: nil)
            return
        }
        let key = ObjectIdentifier(urlSchemeTask)
        let api = api
        loads[key] = Task { [weak self] in
            let answer: (Int, Data, String, String?)
            do {
                let file = try await api.getStudioFile(address)
                answer = (200, file.bytes, file.contentType, file.contentSecurityPolicy)
            } catch {
                answer = ((error as? APIError)?.statusCode ?? 502, Data(), "text/plain", nil)
            }
            guard let self, self.loads.removeValue(forKey: key) != nil else { return }
            Self.answer(urlSchemeTask, url: url, status: answer.0, body: answer.1, contentType: answer.2, policy: answer.3)
        }
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: any WKURLSchemeTask) {
        loads.removeValue(forKey: ObjectIdentifier(urlSchemeTask))?.cancel()
    }

    private static func answer(
        _ task: any WKURLSchemeTask, url: URL, status: Int, body: Data, contentType: String, policy: String?
    ) {
        let headers = [
            "Content-Type": contentType,
            "Content-Length": String(body.count),
            "Content-Security-Policy": policy ?? StudioAddress.fallbackPolicy,
            "Cache-Control": "no-store",
            "X-Content-Type-Options": "nosniff",
        ]
        guard let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers) else {
            task.didFailWithError(URLError(.cannotParseResponse))
            return
        }
        task.didReceive(response)
        if task.request.httpMethod != "HEAD" { task.didReceive(body) }
        task.didFinish()
    }
}
