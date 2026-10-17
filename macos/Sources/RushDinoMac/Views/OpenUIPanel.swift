import AppKit
import Observation
import RushDinoCore
import SwiftUI
import WebKit

struct OpenUIPanelButton: View {
    let store: AppStore
    let conversationID: String
    let messageID: String
    let panel: PanelDocument
    @State private var showingPanel = false

    var body: some View {
        if panel.supportsNativeRenderer, !messageID.isEmpty {
            Button { showingPanel = true } label: {
                Label("Open interactive view", systemImage: "rectangle.and.hand.point.up.left")
            }
                .controlSize(.small)
                .accessibilityLabel("Open interactive view")
                .sheet(isPresented: $showingPanel) {
                    if let api = store.api {
                        OpenUIPanelSheet(
                            api: api,
                            conversationID: conversationID,
                            messageID: messageID,
                            panel: panel,
                            store: store
                        )
                        .frame(minWidth: 760, idealWidth: 960, minHeight: 500, idealHeight: 700)
                        .controlKit()
                        .hintHost()
                    } else {
                        ContentUnavailableView("Panel unavailable", systemImage: "exclamationmark.triangle")
                            .frame(width: 500, height: 300)
                    }
                }
        }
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

    func close() {
        closed = true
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

private struct OpenUIPanelSheet: View {
    @State private var session: OpenUIPanelSession
    let store: AppStore
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme

    init(api: APIClient, conversationID: String, messageID: String, panel: PanelDocument, store: AppStore) {
        let session = OpenUIPanelSession(
            api: api, conversationID: conversationID, messageID: messageID, panel: panel
        )
        _session = State(initialValue: session)
        self.store = store
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Image(systemName: "rectangle.and.hand.point.up.left")
                    .font(.system(size: 17))
                    .foregroundStyle(Theme.icon)
                    .frame(width: 32, height: 32)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Interactive view")
                        .font(.system(size: Theme.headline, weight: .semibold))
                        .accessibilityAddTraits(.isHeader)
                    Text(snapshotLabel)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
            .padding(.horizontal, 24)
            .frame(height: 72)

            Rectangle().fill(Theme.border).frame(height: 1)

            if let notice = session.notice {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "info.circle")
                    Text(notice).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .padding(.horizontal, 24)
                .padding(.vertical, 12)
                .background(Theme.fill)
                .accessibilityElement(children: .combine)
            }

            if session.rendererFailed {
                fallback
            } else if session.loadedState, let url = session.assetURL {
                ZStack {
                    PanelRendererWebView(
                        session: session,
                        assetURL: url,
                        dark: colorScheme == .dark,
                        onOpenEntity: { actionID in
                            Task {
                                guard let response = await session.performAction(actionID) else { return }
                                dismiss()
                                store.openPanelEntity(response)
                            }
                        }
                    )
                    .id(session.generationId)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)

                    if !session.ready {
                        ProgressView("Preparing interactive view…")
                            .padding(24)
                            .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
                    }
                }
            } else {
                VStack(spacing: 12) {
                    ProgressView()
                    Text("Loading saved view…")
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.textMuted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .task { await session.loadState() }
        .onDisappear { session.close() }
    }

    private var snapshotLabel: String {
        guard let date = ServerDate.parse(session.panel.snapshotAt) else { return "Saved snapshot" }
        return "Snapshot · \(ServerDate.dateTime(date))"
    }

    private var fallback: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Label("Text summary", systemImage: "text.alignleft")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.textMuted)
                Text(session.panel.fallbackText)
                    .font(.system(size: Theme.body))
                    .lineSpacing(4)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(24)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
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
