import AppKit
import CryptoKit
import Foundation
import RushDinoCore
import SwiftUI
import WebKit

/// Loads the production local panel bundle in the production WKWebView host,
/// then drives its DOM controls through the authenticated native bridge.
@MainActor
func openUIPanelRendererRoundTrip() async throws {
    let panel = try openUISmokePanel()
    let secret = String(repeating: "ab", count: 32)
    let configuration = URLSessionConfiguration.ephemeral
    configuration.protocolClasses = [OpenUISmokeURLProtocol.self]
    let session = URLSession(configuration: configuration)
    defer {
        session.invalidateAndCancel()
        OpenUISmokeURLProtocol.install(nil)
    }

    let api = APIClient(baseURL: "https://openui-smoke.invalid", secretHex: secret, session: session)
    let server = OpenUISmokeServer(secretHex: secret, panel: panel)
    OpenUISmokeURLProtocol.install { server.respond(to: $0) }

    let panelSession = OpenUIPanelSession(
        api: api, conversationID: "desktop", messageID: "smoke-message", panel: panel
    )
    defer { panelSession.close() }
    await panelSession.loadState()
    guard panelSession.loadedState, !panelSession.rendererFailed,
          let assetURL = panelSession.assetURL, assetURL.lastPathComponent == "panel.html" else {
        throw APIError(message: "OpenUI smoke: panel state or packaged renderer did not load")
    }

    var acceptedAction: String?
    var actionResponse: PanelActionResponse?
    var actionTask: Task<Void, Never>?
    let webView = PanelRendererWebView(
        session: panelSession,
        assetURL: assetURL,
        dark: false,
        onOpenEntity: { actionID in
            acceptedAction = actionID
            actionTask = Task { actionResponse = await panelSession.performAction(actionID) }
        }
    )
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 900, height: 640),
        styleMask: [.titled, .closable],
        backing: .buffered,
        defer: false
    )
    // Swift owns this window through the round trip and releases it after close.
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: webView)
    window.center()
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
    defer { window.close() }

    try await openUISmokeWait(timeout: 12) {
        panelSession.ready || panelSession.rendererFailed
    }
    guard let hostedWebView = openUISmokeFindWebView(in: window.contentView) else {
        throw APIError(message: "OpenUI smoke: WKWebView was not mounted")
    }
    guard panelSession.ready else {
        throw APIError(message: "OpenUI smoke: \(panelSession.notice ?? "renderer did not become ready")")
    }
    let title = try await hostedWebView.evaluateJavaScript("document.querySelector('.panel-text')?.textContent") as? String
    guard title == "Native panel smoke" else {
        throw APIError(message: "OpenUI smoke: rendered panel content did not appear")
    }

    _ = try await hostedWebView.evaluateJavaScript("""
        (() => {
          const filter = document.querySelector('select[aria-label="Filter Tasks by status"]');
          if (!(filter instanceof HTMLSelectElement)) throw new Error('filter control missing');
          filter.value = 'open';
          filter.dispatchEvent(new Event('change', { bubbles: true }));
          return true;
        })()
        """)
    do {
        try await openUISmokeWait(timeout: 8) {
            server.savedState?.filter == "open" && panelSession.state.filter == "open"
        }
    } catch {
        throw APIError(message: "OpenUI smoke: state save timed out; native=\(panelSession.state.filter) saved=\(server.savedState?.filter ?? "none") notice=\(panelSession.notice ?? "none") authFailures=\(server.authorizationFailures)")
    }

    _ = try await hostedWebView.evaluateJavaScript("document.querySelector('.panel-open-button')?.click()")
    try await openUISmokeWait(timeout: 8) { actionResponse != nil }
    await actionTask?.value
    guard acceptedAction == "tasks:smoke-task",
          actionResponse == PanelActionResponse(kind: "openEntity", entityType: .task, entityId: "smoke-task"),
          server.actionCount == 1, server.authorizationFailures == 0 else {
        throw APIError(message: "OpenUI smoke: the rendered action did not complete through the signed host API")
    }
    window.close()
    let transcript = try await openUISmokeInlineTranscript(api: api, panel: panel, server: server)
    let artifactURL = try writeOpenUISmokeArtifact(
        panel: panel, server: server, assetURL: assetURL, transcript: transcript
    )
    print("smoke: native WKWebView rendered the panel, saved an interaction, and admitted one signed action; \(transcript.panels) inline panels held at most \(transcript.mountedRendererSamples.max() ?? 0) renderers (cap \(transcript.rendererCap)); artifact \(artifactURL.path)")
}

private struct OpenUISmokeTranscript: Encodable {
    let panels: Int
    let viewportHeight: Double
    let rendererCap: Int
    let mountedRendererSamples: [Int]
    let firstPanelUnmountedAtBottom: Bool
    let transcriptHeightStable: Bool
    let remountRestoredFilter: String
}

/// Hosts a long transcript of inline panels and scrolls it end to end: only panels
/// near the viewport hold a WKWebView, and a remounted panel restores saved controls.
@MainActor
private func openUISmokeInlineTranscript(
    api: APIClient,
    panel: PanelDocument,
    server: OpenUISmokeServer
) async throws -> OpenUISmokeTranscript {
    let count = 25
    let sessions = (0..<count).map { _ in
        OpenUIPanelSession(api: api, conversationID: "desktop", messageID: "smoke-message", panel: panel)
    }
    defer { sessions.forEach { $0.close() } }
    let root = ScrollView {
        LazyVStack(alignment: .leading, spacing: 8) {
            ForEach(0..<count, id: \.self) { index in
                VStack(alignment: .leading, spacing: 6) {
                    Text("Agent reply \(index)")
                    OpenUIInlinePanelView(session: sessions[index], onOpenEntity: { _ in })
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            }
        }
    }
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 900, height: 640),
        styleMask: [.titled, .closable],
        backing: .buffered,
        defer: false
    )
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: root)
    window.center()
    window.makeKeyAndOrderFront(nil)
    defer { window.close() }

    do {
        try await openUISmokeWait(timeout: 12) { sessions[0].ready }
    } catch {
        throw APIError(message: "OpenUI smoke: first inline panel did not mount; mounted=\(sessions.map(\.mounted)) notice=\(sessions[0].notice ?? "none")")
    }
    guard let scrollView = openUISmokeFind(NSScrollView.self, in: window.contentView),
          let document = scrollView.documentView else {
        throw APIError(message: "OpenUI smoke: transcript scroll view is missing")
    }
    let viewportHeight = scrollView.contentView.bounds.height
    let rendererCap = Int(
        ((viewportHeight + 2 * OpenUIInlinePanelView.unmountMargin) / OpenUIInlinePanelView.rendererHeight).rounded(.up)
    ) + 1

    guard let first = openUISmokeWebViews(in: window.contentView).min(by: { $0.convert($0.bounds, to: nil).maxY > $1.convert($1.bounds, to: nil).maxY }) else {
        throw APIError(message: "OpenUI smoke: first inline WKWebView is missing")
    }
    _ = try await first.evaluateJavaScript("""
        (() => {
          const filter = document.querySelector('select[aria-label="Filter Tasks by status"]');
          if (!(filter instanceof HTMLSelectElement)) throw new Error('filter control missing');
          filter.value = 'all';
          filter.dispatchEvent(new Event('change', { bubbles: true }));
          return true;
        })()
        """)
    try await openUISmokeWait(timeout: 8) { server.savedState?.filter == "all" }
    let firstGeneration = sessions[0].generationId
    let topHeight = document.frame.height

    func scroll(to offset: CGFloat) async throws {
        let maxOffset = max(0, document.frame.height - scrollView.contentView.bounds.height)
        scrollView.contentView.scroll(to: NSPoint(x: 0, y: min(max(0, offset), maxOffset)))
        scrollView.reflectScrolledClipView(scrollView.contentView)
        try await Task.sleep(for: .milliseconds(350))
    }

    var samples: [Int] = []
    var offset: CGFloat = 0
    while offset <= document.frame.height {
        try await scroll(to: offset)
        let mounted = sessions.filter(\.mounted).count
        let hosted = openUISmokeWebViews(in: window.contentView).count
        samples.append(max(mounted, hosted))
        offset += viewportHeight / 2
    }
    try await scroll(to: .greatestFiniteMagnitude)
    try await openUISmokeWait(timeout: 8) { sessions[count - 1].ready }
    samples.append(max(sessions.filter(\.mounted).count, openUISmokeWebViews(in: window.contentView).count))
    let firstUnmounted = !sessions[0].mounted
    guard samples.max() ?? 0 <= rendererCap, firstUnmounted else {
        throw APIError(message: "OpenUI smoke: inline renderers were not bounded; samples=\(samples) cap=\(rendererCap) firstMounted=\(sessions[0].mounted)")
    }

    try await scroll(to: 0)
    try await openUISmokeWait(timeout: 12) { sessions[0].ready }
    guard sessions[0].generationId != firstGeneration,
          let remounted = openUISmokeWebViews(in: window.contentView).min(by: { $0.convert($0.bounds, to: nil).maxY > $1.convert($1.bounds, to: nil).maxY }) else {
        throw APIError(message: "OpenUI smoke: first inline panel did not remount")
    }
    let restored = try await remounted.evaluateJavaScript(
        "document.querySelector('select[aria-label=\"Filter Tasks by status\"]')?.value"
    ) as? String ?? "missing"
    guard restored == "all" else {
        throw APIError(message: "OpenUI smoke: remounted panel lost its saved filter (\(restored))")
    }
    return OpenUISmokeTranscript(
        panels: count,
        viewportHeight: viewportHeight,
        rendererCap: rendererCap,
        mountedRendererSamples: samples,
        firstPanelUnmountedAtBottom: firstUnmounted,
        transcriptHeightStable: abs(document.frame.height - topHeight) <= 1,
        remountRestoredFilter: restored
    )
}

@MainActor
private func openUISmokeWait(
    timeout: TimeInterval,
    until predicate: @MainActor () -> Bool
) async throws {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if predicate() { return }
        try await Task.sleep(for: .milliseconds(20))
    }
    throw APIError(message: "OpenUI smoke: timed out while waiting for the renderer")
}

@MainActor
private func openUISmokeFindWebView(in view: NSView?) -> WKWebView? {
    openUISmokeFind(WKWebView.self, in: view)
}

@MainActor
private func openUISmokeFind<View: NSView>(_ type: View.Type, in view: NSView?) -> View? {
    guard let view else { return nil }
    if let match = view as? View { return match }
    for child in view.subviews {
        if let match = openUISmokeFind(type, in: child) { return match }
    }
    return nil
}

@MainActor
private func openUISmokeWebViews(in view: NSView?) -> [WKWebView] {
    guard let view else { return [] }
    if let webView = view as? WKWebView { return [webView] }
    return view.subviews.flatMap { openUISmokeWebViews(in: $0) }
}

private struct OpenUISmokeManifest: Decodable, Encodable {
    struct Asset: Decodable, Encodable {
        let name: String
        let bytes: Int
    }

    let version: Int
    let libraryId: String
    let libraryVersion: String
    let entry: String
    let assets: [Asset]
}

private struct OpenUISmokeArtifact: Encodable {
    struct Bundle: Encodable {
        let manifest: OpenUISmokeManifest
        let manifestSHA256: String
        let entrySHA256: String
    }

    let status: String
    let renderer: String
    let panelId: String
    let panelSourceHash: String
    let ready: Bool
    let persistedState: PanelState
    let stateVersion: Int
    let actionCount: Int
    let authorizationFailures: Int
    let inlineTranscript: OpenUISmokeTranscript
    let bundle: Bundle
}

private func writeOpenUISmokeArtifact(
    panel: PanelDocument,
    server: OpenUISmokeServer,
    assetURL: URL,
    transcript: OpenUISmokeTranscript
) throws -> URL {
    let manifestURL = assetURL.deletingLastPathComponent().appendingPathComponent("manifest.json")
    let manifestData = try Data(contentsOf: manifestURL)
    let manifest = try JSONDecoder().decode(OpenUISmokeManifest.self, from: manifestData)
    let entryData = try Data(contentsOf: assetURL)
    guard let persistedState = server.savedState else {
        throw APIError(message: "OpenUI smoke: no persisted state to record")
    }
    let artifact = OpenUISmokeArtifact(
        status: "passed",
        renderer: "WKWebView",
        panelId: panel.panelId,
        panelSourceHash: panel.sourceHash,
        ready: true,
        persistedState: persistedState,
        stateVersion: server.stateResponse.version,
        actionCount: server.actionCount,
        authorizationFailures: server.authorizationFailures,
        inlineTranscript: transcript,
        bundle: .init(
            manifest: manifest,
            manifestSHA256: openUISmokeSHA256(manifestData),
            entrySHA256: openUISmokeSHA256(entryData)
        )
    )
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    let data = try encoder.encode(artifact)
    let outputPath = ProcessInfo.processInfo.environment["RUSHDINO_OPENUI_SMOKE_ARTIFACT"]
        ?? "dist/openui-integration/native/results.json"
    let currentDirectory = URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true)
    let outputURL = URL(fileURLWithPath: outputPath, relativeTo: currentDirectory).standardizedFileURL
    try FileManager.default.createDirectory(
        at: outputURL.deletingLastPathComponent(), withIntermediateDirectories: true
    )
    try data.write(to: outputURL, options: .atomic)
    return outputURL
}

private func openUISmokeSHA256(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

private func openUISmokePanel() throws -> PanelDocument {
    let source = #"root = Panel([Text("Native panel smoke"), DataTable("tasks")])"#
    let hash = SHA256.hash(data: Data(source.utf8)).map { String(format: "%02x", $0) }.joined()
    let object: [String: Any] = [
        "version": 1,
        "libraryId": "rushdino",
        "libraryVersion": "1",
        "panelId": "smoke-panel",
        "source": source,
        "sourceHash": hash,
        "snapshotAt": "2026-10-16T00:00:00Z",
        "fallbackText": "A task row from the native WebKit smoke test.",
        "scopeProjectId": NSNull(),
        "dataBindings": [
            "tasks": [
                "title": "Tasks",
                "entityType": "task",
                "rows": [["id": "smoke-task", "label": "Smoke task", "status": "open"]],
                "counts": [],
            ]
        ],
        "actions": [[
            "id": "tasks:smoke-task",
            "label": "Smoke task",
            "entityType": "task",
            "entityId": "smoke-task",
        ]],
    ]
    let panel = try JSONDecoder().decode(
        PanelDocument.self,
        from: JSONSerialization.data(withJSONObject: object)
    )
    guard panel.supportsNativeRenderer else {
        throw APIError(message: "OpenUI smoke: panel fixture is not supported")
    }
    return panel
}

private final class OpenUISmokeServer: @unchecked Sendable {
    private struct SaveRequest: Decodable {
        let sourceHash: String
        let expectedVersion: Int
        let values: PanelState
    }

    private struct ActionRequest: Decodable {
        let sourceHash: String
        let actionId: String
    }

    private let lock = NSLock()
    private let secret: Data
    private let panel: PanelDocument
    private var seenNonces = Set<String>()
    private var state = PanelStateResponse(sourceHash: "", version: 0, values: .initial)
    private var persistedState: PanelState?
    private var actions = 0
    private var authFailures = 0

    init(secretHex: String, panel: PanelDocument) {
        secret = Signer.decodeHex(secretHex)
        self.panel = panel
        state = PanelStateResponse(sourceHash: panel.sourceHash, version: 0, values: .initial)
    }

    var savedState: PanelState? { lock.withLock { persistedState } }
    var stateResponse: PanelStateResponse { lock.withLock { state } }
    var actionCount: Int { lock.withLock { actions } }
    var authorizationFailures: Int { lock.withLock { authFailures } }

    func respond(to request: URLRequest) -> (Int, Data) {
        lock.withLock {
            guard let url = request.url else { return (400, Data()) }
            let method = request.httpMethod ?? "GET"
            let path = url.path
            let body: Data
            do {
                body = try Self.body(of: request)
            } catch {
                return (400, Data(#"{"error":"invalid request body"}"#.utf8))
            }
            guard Self.verifiesAuthorization(
                request.value(forHTTPHeaderField: "Authorization"),
                method: method,
                path: path,
                body: body,
                secret: secret,
                seenNonces: &seenNonces
            ) else {
                authFailures += 1
                return (401, Data(#"{"error":"unauthorized"}"#.utf8))
            }
            do {
                switch (method, path) {
                case ("GET", "/api/conversations/desktop/messages/smoke-message/panels/smoke-panel/state"):
                    return (200, try JSONEncoder().encode(state))
                case ("PUT", "/api/conversations/desktop/messages/smoke-message/panels/smoke-panel/state"):
                    let save = try JSONDecoder().decode(SaveRequest.self, from: body)
                    guard save.sourceHash == panel.sourceHash, save.expectedVersion == state.version,
                          save.values.isValid(for: panel) else { return (409, Data(#"{"error":"conflict"}"#.utf8)) }
                    persistedState = save.values
                    state = PanelStateResponse(sourceHash: panel.sourceHash, version: state.version + 1, values: save.values)
                    return (200, try JSONEncoder().encode(state))
                case ("POST", "/api/conversations/desktop/messages/smoke-message/panels/smoke-panel/actions"):
                    let action = try JSONDecoder().decode(ActionRequest.self, from: body)
                    guard action.sourceHash == panel.sourceHash, action.actionId == "tasks:smoke-task" else {
                        return (400, Data(#"{"error":"invalid action"}"#.utf8))
                    }
                    actions += 1
                    return (200, try JSONEncoder().encode(PanelActionResponse(
                        kind: "openEntity", entityType: .task, entityId: "smoke-task"
                    )))
                default:
                    return (404, Data(#"{"error":"not found"}"#.utf8))
                }
            } catch {
                return (400, Data(#"{"error":"invalid request"}"#.utf8))
            }
        }
    }

    private static func verifiesAuthorization(
        _ header: String?,
        method: String,
        path: String,
        body: Data,
        secret: Data,
        seenNonces: inout Set<String>
    ) -> Bool {
        guard let header, header.hasPrefix("HMAC-SHA256 "),
              let token = header.split(separator: " ", maxSplits: 1).last else { return false }
        let parts = token.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3, let timestamp = UInt64(parts[0]) else { return false }
        let nonce = String(parts[1])
        let now = UInt64(Date().timeIntervalSince1970)
        let clockSkew = timestamp >= now ? timestamp - now : now - timestamp
        guard clockSkew <= 60,
              nonce.utf8.count == 32,
              nonce.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
              seenNonces.insert(nonce).inserted else { return false }
        let expected = Signer.authorization(
            secret: secret,
            method: method,
            path: path,
            body: body,
            timestamp: timestamp,
            nonce: nonce
        )
        return header == expected
    }

    private static func body(of request: URLRequest) throws -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = buffer.withUnsafeMutableBufferPointer {
                stream.read($0.baseAddress!, maxLength: $0.count)
            }
            if count == 0 { return data }
            if count < 0 { throw stream.streamError ?? URLError(.cannotDecodeContentData) }
            data.append(contentsOf: buffer.prefix(count))
        }
    }
}

private final class OpenUISmokeURLProtocol: URLProtocol, @unchecked Sendable {
    private final class HandlerStorage: @unchecked Sendable {
        private let lock = NSLock()
        private var handler: (@Sendable (URLRequest) -> (Int, Data))?

        func install(_ handler: (@Sendable (URLRequest) -> (Int, Data))?) {
            lock.withLock { self.handler = handler }
        }

        func response(for request: URLRequest) -> (Int, Data) {
            lock.withLock { handler?(request) ?? (500, Data()) }
        }
    }

    private static let handlers = HandlerStorage()

    static func install(_ handler: (@Sendable (URLRequest) -> (Int, Data))?) {
        handlers.install(handler)
    }

    override class func canInit(with request: URLRequest) -> Bool {
        request.url?.host == "openui-smoke.invalid"
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url else {
            client?.urlProtocol(self, didFailWithError: APIError(message: "OpenUI smoke request URL is missing"))
            return
        }
        let (status, data) = Self.handlers.response(for: request)
        let response = HTTPURLResponse(
            url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
