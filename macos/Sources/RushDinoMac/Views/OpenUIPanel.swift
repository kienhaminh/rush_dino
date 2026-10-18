import AppKit
import Observation
import RushDinoCore
import SwiftUI
import WebKit

/// Renders a message's panel inline, mounting its WKWebView only near the viewport.
struct OpenUIInlinePanel: View {
    let store: AppStore
    let conversationID: String
    let messageID: String
    let panel: PanelDocument

    var body: some View {
        if panel.supportsNativeRenderer, !messageID.isEmpty, let api = store.api {
            OpenUIInlinePanelView(
                api: api,
                conversationID: conversationID,
                messageID: messageID,
                panel: panel,
                onOpenEntity: { store.openPanelEntity($0) }
            )
        }
    }
}

struct OpenUIInlinePanelView: View {
    static let rendererHeight: CGFloat = 380
    // Separate enter/leave distances keep a panel on the boundary from remounting.
    static let mountMargin: CGFloat = 300
    static let unmountMargin: CGFloat = 600

    @State private var session: OpenUIPanelSession
    @State private var reservedHeight: CGFloat?
    let onOpenEntity: (PanelActionResponse) -> Void
    @Environment(\.colorScheme) private var colorScheme

    init(
        api: APIClient,
        conversationID: String,
        messageID: String,
        panel: PanelDocument,
        onOpenEntity: @escaping (PanelActionResponse) -> Void
    ) {
        self.init(
            session: OpenUIPanelSession(
                api: api, conversationID: conversationID, messageID: messageID, panel: panel
            ),
            onOpenEntity: onOpenEntity
        )
    }

    init(session: OpenUIPanelSession, onOpenEntity: @escaping (PanelActionResponse) -> Void) {
        _session = State(initialValue: session)
        self.onOpenEntity = onOpenEntity
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            Rectangle().fill(Theme.border).frame(height: 1)
            content
            Rectangle().fill(Theme.border).frame(height: 1)
            footer
        }
        .background(Theme.surface)
        .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
        .frame(minHeight: session.ready ? nil : reservedHeight, alignment: .top)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
            if session.ready { reservedHeight = height }
        }
        .background { visibilityProbes }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Interactive panel")
        .task { await session.loadState() }
        .onDisappear { session.unmount() }
    }

    /// Invisible frames taller than the panel report when it nears or leaves the viewport.
    private var visibilityProbes: some View {
        ZStack {
            Color.clear
                .frame(height: Self.rendererHeight + 2 * Self.mountMargin)
                .onScrollVisibilityChange(threshold: 0.01) { near in
                    if near { session.mount() }
                }
            Color.clear
                .frame(height: Self.rendererHeight + 2 * Self.unmountMargin)
                .onScrollVisibilityChange(threshold: 0.01) { near in
                    if !near { session.unmount() }
                }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var header: some View {
        HStack(spacing: 8) {
            Image(systemName: "rectangle.and.hand.point.up.left")
                .font(.system(size: 13))
                .foregroundStyle(Theme.accent)
                .accessibilityHidden(true)
            Text("Interactive view")
                .font(.system(size: Theme.secondary, weight: .semibold))
                .accessibilityAddTraits(.isHeader)
            Text("Read-only")
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(Theme.textMuted)
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(Theme.fill, in: Capsule())
            Spacer(minLength: 8)
            Text(snapshotLabel)
                .font(.system(size: 11.5))
                .monospacedDigit()
                .foregroundStyle(Theme.textMuted)
                .lineLimit(1)
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 36)
    }

    @ViewBuilder
    private var content: some View {
        if session.rendererFailed {
            VStack(alignment: .leading, spacing: 8) {
                Label("Interactive view unavailable", systemImage: "exclamationmark.triangle")
                    .font(.system(size: Theme.secondary, weight: .semibold))
                summary
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            ZStack {
                if session.mounted, session.loadedState, let url = session.assetURL {
                    PanelRendererWebView(
                        session: session,
                        assetURL: url,
                        dark: colorScheme == .dark,
                        onOpenEntity: { actionID in
                            Task {
                                guard let response = await session.performAction(actionID) else { return }
                                onOpenEntity(response)
                            }
                        }
                    )
                    .id(session.generationId)
                    .opacity(session.ready ? 1 : 0)
                }
                if !session.ready {
                    ScrollView { summary.padding(12) }
                        .accessibilityLabel("Interactive panel summary")
                }
            }
            .frame(maxWidth: .infinity)
            .frame(height: Self.rendererHeight)
        }
    }

    private var summary: some View {
        Text(session.panel.fallbackText)
            .font(.system(size: Theme.secondary))
            .foregroundStyle(Theme.textMuted)
            .lineSpacing(3)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var footer: some View {
        HStack(spacing: 6) {
            if session.ready, session.notice == nil {
                Image(systemName: "checkmark").accessibilityHidden(true)
            }
            Text(session.notice ?? (session.ready
                ? "Panel ready"
                : session.mounted && !session.rendererFailed ? "Preparing interactive view…" : "Read-only snapshot"))
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .font(.system(size: 11.5))
        .foregroundStyle(Theme.textMuted)
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .frame(minHeight: 32)
    }

    private var snapshotLabel: String {
        guard let date = ServerDate.parse(session.panel.snapshotAt) else { return "Saved snapshot" }
        return "Snapshot \(ServerDate.dateTime(date))"
    }
}

@MainActor
@Observable
final class OpenUIPanelSession {
    let api: APIClient
    let conversationID: String
    let messageID: String
    let panel: PanelDocument
    var state = PanelState.initial
    var generationId = UUID().uuidString
    var notice: String?
    var loadedState = false
    var loadingState = false
    var ready = false
    var mounted = false
    var rendererFailed = false
    var lastEventId = 0
    @ObservationIgnored private var writer: PanelStateWriteQueue?
    @ObservationIgnored private var closed = false
    @ObservationIgnored private var actionInFlight = false

    init(api: APIClient, conversationID: String, messageID: String, panel: PanelDocument) {
        self.api = api
        self.conversationID = conversationID
        self.messageID = messageID
        self.panel = panel
    }

    var assetURL: URL? {
        Bundle.main.url(forResource: "panel", withExtension: "html", subdirectory: "OpenUI")
    }

    func loadState() async {
        guard !loadedState, !loadingState else { return }
        loadingState = true
        defer {
            loadingState = false
            loadedState = true
        }
        do {
            let response = try await api.getPanelState(
                conversationID: conversationID, messageID: messageID, panelID: panel.panelId
            )
            guard !closed else { return }
            guard response.sourceHash == panel.sourceHash, response.values.isValid(for: panel) else {
                notice = "This panel changed since it was saved. Its current summary is still available below."
                rendererFailed = true
                return
            }
            state = response.values
            writer = PanelStateWriteQueue(
                panel: panel,
                initial: response,
                save: { [api, conversationID, messageID, panel] version, values in
                    try await api.savePanelState(
                        conversationID: conversationID,
                        messageID: messageID,
                        panelID: panel.panelId,
                        sourceHash: panel.sourceHash,
                        expectedVersion: version,
                        values: values
                    )
                },
                reload: { [api, conversationID, messageID, panel] in
                    try await api.getPanelState(
                        conversationID: conversationID,
                        messageID: messageID,
                        panelID: panel.panelId
                    )
                }
            )
            if assetURL == nil {
                rendererFailed = true
                notice = "The interactive renderer is missing from this app. The panel summary is shown below."
            }
        } catch {
            guard !closed else { return }
            notice = "Saved panel state could not be loaded. This view will use its defaults for now."
            if assetURL == nil {
                rendererFailed = true
                notice = "The interactive renderer is unavailable. The panel summary is shown below."
            }
        }
    }

    @discardableResult
    func receive(_ value: JSONValue) -> PanelBridgeEvent? {
        guard !closed,
              let event = PanelBridgeValidator.validate(
                value, panel: panel, generationId: generationId, lastEventId: lastEventId
              ),
              let eventID = value["eventId"]?.intValue else { return nil }
        lastEventId = eventID
        switch event {
        case .ready:
            guard !ready else { return nil }
            ready = true
            return .ready
        case .stateChanged(let next):
            guard ready, !actionInFlight else { return nil }
            state = next
            guard let writer else {
                notice = "This view is open with default settings. Changes cannot be saved right now."
                return .stateChanged(next)
            }
            Task { [weak self] in
                let result = await writer.enqueue(next)
                guard let self, !self.closed else { return }
                self.apply(result)
            }
            return .stateChanged(next)
        case .openEntity(let actionID):
            guard ready, !actionInFlight else { return nil }
            return .openEntity(actionID: actionID)
        case .fallback(let reason):
            rendererFailed = true
            notice = reason ?? "The renderer is showing this panel's text summary."
            return .fallback(reason: reason)
        }
    }

    /// Mounts a fresh renderer generation with the current saved controls.
    func mount() {
        guard !closed, !mounted else { return }
        generationId = UUID().uuidString
        lastEventId = 0
        ready = false
        mounted = true
    }

    /// Drops the renderer but keeps the write queue, so pending saves still land.
    func unmount() {
        mounted = false
        ready = false
    }

    func close() {
        closed = true
        mounted = false
        writer = nil
    }

    func rendererDidFail(_ message: String) {
        guard !closed else { return }
        rendererFailed = true
        ready = false
        notice = message
    }

    func beginAction() -> Bool {
        guard !closed, ready, !actionInFlight else { return false }
        actionInFlight = true
        return true
    }

    func endAction() {
        actionInFlight = false
    }

    private func apply(_ result: PanelStateWriteOutcome) {
        switch result {
        case .saved, .queued:
            break
        case .conflict(let current):
            notice = "Another window changed this panel's saved view. I reloaded its latest settings; choose again to save a new change."
            if let current, current.sourceHash == panel.sourceHash, current.values.isValid(for: panel) {
                state = current.values
                generationId = UUID().uuidString
                lastEventId = 0
                ready = false
            } else {
                rendererFailed = true
            }
        case .failed:
            notice = "Panel settings could not be saved. Your current view remains open."
        }
    }

    func performAction(_ actionID: String) async -> PanelActionResponse? {
        guard let action = panel.actions.first(where: { $0.id == actionID }), beginAction() else { return nil }
        defer { endAction() }
        do {
            let response = try await api.performPanelAction(
                conversationID: conversationID,
                messageID: messageID,
                panelID: panel.panelId,
                sourceHash: panel.sourceHash,
                actionID: actionID
            )
            guard !closed, response.kind == "openEntity",
                  response.entityType == action.entityType,
                  response.entityId == action.entityId else {
                notice = "The server did not confirm this panel action."
                return nil
            }
            return response
        } catch {
            notice = "This item could not be opened. Refresh the conversation and try again."
            return nil
        }
    }
}

struct PanelRendererWebView: NSViewRepresentable {
    let session: OpenUIPanelSession
    let assetURL: URL
    let dark: Bool
    let onOpenEntity: (String) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(session: session, assetURL: assetURL, dark: dark, onOpenEntity: onOpenEntity) }

    func makeNSView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.preferences.tabFocusesLinks = true
        let handler = WeakPanelScriptHandler(context.coordinator)
        context.coordinator.handler = handler
        configuration.userContentController.add(handler, name: "panel")

        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        view.allowsBackForwardNavigationGestures = false
        view.loadFileURL(assetURL, allowingReadAccessTo: assetURL.deletingLastPathComponent())
        context.coordinator.webView = view
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        context.coordinator.session = session
        context.coordinator.dark = dark
        context.coordinator.onOpenEntity = onOpenEntity
    }

    static func dismantleNSView(_ view: WKWebView, coordinator: Coordinator) {
        view.stopLoading()
        view.navigationDelegate = nil
        view.uiDelegate = nil
        view.configuration.userContentController.removeScriptMessageHandler(forName: "panel")
        coordinator.handler?.owner = nil
        coordinator.handler = nil
        coordinator.readyWatchdog?.cancel()
        coordinator.readyWatchdog = nil
        coordinator.webView = nil
        coordinator.session = nil
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        weak var session: OpenUIPanelSession?
        weak var webView: WKWebView?
        fileprivate weak var handler: WeakPanelScriptHandler?
        let assetURL: URL
        var dark: Bool
        var onOpenEntity: (String) -> Void
        private var didAllowInitialNavigation = false
        private var didSendMount = false
        fileprivate var readyWatchdog: Task<Void, Never>?

        init(session: OpenUIPanelSession, assetURL: URL, dark: Bool, onOpenEntity: @escaping (String) -> Void) {
            self.session = session
            self.assetURL = assetURL.standardizedFileURL
            self.dark = dark
            self.onOpenEntity = onOpenEntity
        }

        func receive(_ message: WKScriptMessage) {
            guard message.frameInfo.isMainFrame,
                  message.frameInfo.securityOrigin.protocol == "file",
                  let view = message.webView,
                  view.url?.standardizedFileURL == assetURL,
                  message.frameInfo.request.url?.standardizedFileURL == assetURL,
                  let session,
                  let encoded = try? JSONSerialization.data(withJSONObject: message.body),
                  encoded.count <= 8 * 1024 else { return }
            let value = JSONValue.parse(encoded)
            guard let event = session.receive(value) else { return }
            if case .ready = event {
                readyWatchdog?.cancel()
                readyWatchdog = nil
            }
            if case .openEntity(let actionID) = event { onOpenEntity(actionID) }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            guard self.webView === webView, !didSendMount,
                  let session, let panel = try? JSONEncoder().encode(session.panel),
                  let panelObject = try? JSONSerialization.jsonObject(with: panel),
                  let state = try? JSONEncoder().encode(session.state),
                  let stateObject = try? JSONSerialization.jsonObject(with: state) else { return }
            didSendMount = true
            readyWatchdog?.cancel()
            readyWatchdog = Task { [weak self, weak session] in
                do { try await Task.sleep(for: .seconds(8)) } catch { return }
                guard let self, let session, !session.ready, !session.rendererFailed else { return }
                self.readyWatchdog = nil
                session.rendererDidFail("The interactive renderer did not become ready. Its text summary is shown below.")
            }
            let mount: [String: Any] = [
                "protocolVersion": 1,
                "panel": panelObject,
                "generationId": session.generationId,
                "state": stateObject,
                "dark": dark,
            ]
            Task { [weak session] in
                do {
                    _ = try await webView.callAsyncJavaScript(
                        "window.receivePanel(mount)",
                        arguments: ["mount": mount],
                        in: nil,
                        contentWorld: .page
                    )
                } catch {
                    session?.rendererDidFail("The interactive view could not be mounted. Its text summary is shown below.")
                }
            }
        }

        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
        ) {
            let allowed = !didAllowInitialNavigation
                && navigationAction.targetFrame?.isMainFrame == true
                && navigationAction.navigationType == .other
                && navigationAction.request.url?.standardizedFileURL == assetURL
            if allowed { didAllowInitialNavigation = true }
            decisionHandler(allowed ? .allow : .cancel)
        }

        func webView(
            _ webView: WKWebView,
            createWebViewWith configuration: WKWebViewConfiguration,
            for navigationAction: WKNavigationAction,
            windowFeatures: WKWindowFeatures
        ) -> WKWebView? { nil }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            session?.rendererDidFail("The interactive renderer stopped. Its text summary is shown below.")
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            session?.rendererDidFail("The interactive view failed to load. Its text summary is shown below.")
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            session?.rendererDidFail("The interactive view is unavailable. Its text summary is shown below.")
        }
    }
}

@MainActor
private final class WeakPanelScriptHandler: NSObject, WKScriptMessageHandler {
    weak var owner: PanelRendererWebView.Coordinator?

    init(_ owner: PanelRendererWebView.Coordinator) { self.owner = owner }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        owner?.receive(message)
    }
}

extension AppStore {
    func openPanelEntity(_ response: PanelActionResponse) {
        guard response.kind == "openEntity" else { return }
        switch response.entityType {
        case .project:
            openProject(response.entityId)
        case .task:
            openTaskActivity(taskID: response.entityId)
        case .workflow:
            openWorkflow(response.entityId)
            Task {
                await loadWorkflows()
                await loadWorkflow(response.entityId)
            }
        }
    }
}
