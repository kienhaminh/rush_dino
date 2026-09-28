import AVFoundation
import Foundation
import Observation
import WebKit
import RushDinoCore

@MainActor
@Observable
final class DictationController: NSObject, WKNavigationDelegate, WKUIDelegate {
    enum Phase: Equatable {
        case idle
        case requestingPermission
        case checkingAvailability
        case loading
        case connecting
        case listening
        case finalizing
        case error(String)

        var isActive: Bool {
            switch self {
            case .idle, .error: false
            default: true
            }
        }

        var statusMessage: String? {
            switch self {
            case .idle: nil
            case .requestingPermission: "Allow microphone access to start dictation."
            case .checkingAvailability: "Checking dictation availability…"
            case .loading: "Connecting to dictation…"
            case .connecting: "Starting microphone…"
            case .listening: "Listening. Stop when you’re done."
            case .finalizing: "Finishing dictation…"
            case .error(let message): message
            }
        }
    }

    private(set) var phase: Phase = .idle
    private(set) var transcript = ""

    var hasPeerView: Bool { webView != nil }
    var isActive: Bool { phase.isActive }
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var api: APIClient?
    @ObservationIgnored private var prefix = ""
    @ObservationIgnored private var onDraftUpdate: (@MainActor (String) -> Void)?
    @ObservationIgnored private var webView: WKWebView?
    @ObservationIgnored private var scriptHandler: WeakDictationMessageHandler?
    @ObservationIgnored private var pageRequest: URLRequest?
    @ObservationIgnored private var pageLoaded = false
    @ObservationIgnored private var socket: URLSessionWebSocketTask?
    @ObservationIgnored private var socketStartSent = false
    @ObservationIgnored private var finishFramePending = false
    @ObservationIgnored private var finishFrameSent = false
    @ObservationIgnored private var finishDeadline: Task<Void, Never>?
    @ObservationIgnored private var sessionDeadline: Task<Void, Never>?
    @ObservationIgnored private var startupDeadline: Task<Void, Never>?

    func start(api: APIClient, draft: String, onDraftUpdate: @escaping @MainActor (String) -> Void) {
        guard !phase.isActive else { return }
        invalidateSession(sendCancel: false)
        generation += 1
        let currentGeneration = generation
        self.api = api
        prefix = draft
        transcript = ""
        self.onDraftUpdate = onDraftUpdate
        phase = .checkingAvailability

        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let capabilities = try await api.getJSON("/api/dictation/capabilities")
                guard self.generation == currentGeneration else { return }
                guard capabilities["available"]?.boolValue == true else {
                    let reason = capabilities["reason"]?.stringValue
                    self.fail(self.safeCapabilityReason(reason))
                    return
                }
                guard let baseURL = Self.localBaseURL(api.baseURL),
                      let clientURL = Self.endpoint(baseURL, path: "/api/dictation/client") else {
                    self.fail("Could not connect to the local dictation service. Try again.")
                    return
                }

                self.phase = .requestingPermission
                let permissionError = await self.microphonePermissionError()
                guard self.generation == currentGeneration else { return }
                if let permissionError {
                    self.fail(permissionError)
                    return
                }

                var request = URLRequest(url: clientURL, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
                request.httpMethod = "GET"
                request.httpShouldHandleCookies = false
                request.setValue(api.authorization(method: "GET", path: "/api/dictation/client"), forHTTPHeaderField: "Authorization")
                self.prepareWebView(request: request, generation: currentGeneration)
                self.phase = .loading
                self.startupDeadline = Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .seconds(25))
                    guard !Task.isCancelled, self?.generation == currentGeneration else { return }
                    self?.fail("Dictation could not start in time. Check your microphone and try again.")
                }
            } catch {
                guard self.generation == currentGeneration else { return }
                self.fail("Could not check dictation availability. Check the local server and try again.")
            }
        }
    }

    func stop() {
        guard phase == .listening else { return }
        phase = .finalizing
        let currentGeneration = generation
        finishDeadline?.cancel()
        finishDeadline = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(20))
            guard !Task.isCancelled, self?.generation == currentGeneration else { return }
            self?.fail("Dictation did not finish in time. Your draft is ready to review.")
        }
        callPage("window.rushdinoDictation?.finish()", generation: currentGeneration, failure: "Could not finish dictation. Your draft is ready to review.")
    }

    func cancel() {
        guard phase.isActive || webView != nil else { return }
        invalidateSession(sendCancel: true)
        generation += 1
        phase = .idle
        transcript = ""
        prefix = ""
        onDraftUpdate = nil
    }

    func mountPeerView() -> WKWebView? {
        guard let webView else { return nil }
        if !pageLoaded, let request = pageRequest {
            pageLoaded = true
            webView.load(request)
        }
        return webView
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        let isCurrent = webView === self.webView && phase.isActive
        decisionHandler(isCurrent && Self.isClientURL(navigationAction.request.url, baseURL: api.flatMap { Self.localBaseURL($0.baseURL) }) ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse, decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
        let isClient = webView === self.webView && phase.isActive
            && Self.isClientURL(navigationResponse.response.url, baseURL: api.flatMap { Self.localBaseURL($0.baseURL) })
        decisionHandler(isClient && navigationResponse.canShowMIMEType ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        guard webView === self.webView, phase.isActive else { return }
        fail("Could not load the local dictation page. Try again.")
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        guard webView === self.webView, phase.isActive else { return }
        fail("The local dictation page stopped unexpectedly. Try again.")
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        nil
    }

    func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType, decisionHandler: @escaping (WKPermissionDecision) -> Void) {
        let expected = api.flatMap { Self.localBaseURL($0.baseURL) }
        let isExpectedOrigin = expected.map { origin.protocol == "http" && origin.host == "127.0.0.1" && origin.port == $0.port } ?? false
        let allowsAudio = webView === self.webView && phase.isActive && frame.isMainFrame && type == .microphone && isExpectedOrigin
        decisionHandler(allowsAudio ? .grant : .deny)
    }

    private func microphonePermissionError() async -> String? {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            return nil
        case .notDetermined:
            let granted = await withCheckedContinuation { continuation in
                AVCaptureDevice.requestAccess(for: .audio) { continuation.resume(returning: $0) }
            }
            return granted ? nil : Self.microphonePermissionMessage
        case .denied, .restricted:
            return Self.microphonePermissionMessage
        @unknown default:
            return "Microphone access is unavailable. Check System Settings and try again."
        }
    }

    private func prepareWebView(request: URLRequest, generation: Int) {
        let contentController = WKUserContentController()
        let handler = WeakDictationMessageHandler(controller: self, generation: generation)
        contentController.add(handler, name: "dictation")

        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.userContentController = contentController
        configuration.mediaTypesRequiringUserActionForPlayback = []

        let webView = WKWebView(frame: .zero, configuration: configuration)
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.allowsBackForwardNavigationGestures = false
        self.webView = webView
        scriptHandler = handler
        pageRequest = request
        pageLoaded = false
    }

    fileprivate func handlePageMessage(_ data: Data, generation messageGeneration: Int) {
        guard generation == messageGeneration, phase.isActive,
              let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = payload["type"] as? String else { return }

        switch type {
        case "ready":
            guard phase == .loading else { return }
            phase = .connecting
            callPage("window.rushdinoDictation?.start()", generation: messageGeneration, failure: "Could not start the microphone. Try again.")
        case "offer":
            guard let sdp = payload["sdp"] as? String, !sdp.isEmpty, sdp.utf8.count <= 64 * 1024, socket == nil else {
                fail("Could not start the microphone connection. Try again.")
                return
            }
            connectSocket(sdp: sdp, generation: messageGeneration)
        case "listening":
            if phase != .finalizing {
                phase = .listening
                startupDeadline?.cancel()
                startupDeadline = nil
                sessionDeadline = Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .seconds(300))
                    guard !Task.isCancelled, self?.generation == messageGeneration else { return }
                    self?.fail("Dictation reached its five-minute limit. Your draft is ready to review.")
                }
            }
        case "finalizing":
            phase = .finalizing
        case "finish":
            finishFramePending = true
            sendFinishIfReady(generation: messageGeneration)
        case "error":
            let message = payload["message"] as? String
            fail(Self.safePageMessage(message))
        default:
            break
        }
    }

    private func connectSocket(sdp: String, generation currentGeneration: Int) {
        guard let api, let baseURL = Self.localBaseURL(api.baseURL),
              let url = Self.endpoint(baseURL, path: "/api/ws/dictation", scheme: "ws") else {
            fail("Could not connect to dictation. Try again.")
            return
        }
        var request = URLRequest(url: url, timeoutInterval: 20)
        request.setValue(api.authorization(method: "GET", path: "/api/ws/dictation"), forHTTPHeaderField: "Authorization")
        let task = URLSession.shared.webSocketTask(with: request)
        socket = task
        socketStartSent = false
        finishFramePending = false
        finishFrameSent = false
        task.resume()

        Task { @MainActor [weak self] in
            do {
                let frame = try Self.encodedFrame(["type": "start", "sdp": sdp])
                try await task.send(.string(frame))
                guard let self, self.generation == currentGeneration, self.socket === task else { return }
                self.socketStartSent = true
                self.receiveNext(from: task, generation: currentGeneration)
                self.sendFinishIfReady(generation: currentGeneration)
            } catch {
                guard let self, self.generation == currentGeneration else { return }
                self.fail("Could not connect dictation. Check the local server and try again.")
            }
        }
    }

    private func receiveNext(from task: URLSessionWebSocketTask, generation currentGeneration: Int) {
        Task { @MainActor [weak self] in
            do {
                let message = try await task.receive()
                guard let self, self.generation == currentGeneration, self.socket === task else { return }
                let data: Data
                switch message {
                case .string(let text): data = Data(text.utf8)
                case .data(let bytes): data = bytes
                @unknown default:
                    self.fail("Dictation returned an unsupported response. Try again.")
                    return
                }
                guard data.count <= 96 * 1024,
                      let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let type = payload["type"] as? String else {
                    self.fail("Dictation returned an invalid response. Try again.")
                    return
                }
                switch type {
                case "answer":
                    guard let sdp = payload["sdp"] as? String, !sdp.isEmpty, sdp.utf8.count <= 64 * 1024 else {
                        self.fail("Could not connect dictation. Try again.")
                        return
                    }
                    self.callPage("window.rushdinoDictation?.answer(sdp)", arguments: ["sdp": sdp], generation: currentGeneration, failure: "Could not connect dictation. Try again.")
                case "transcript":
                    guard let text = payload["text"] as? String, text.utf8.count <= 64 * 1024 else {
                        self.fail("Dictation returned invalid transcript text. Your draft is ready to review.")
                        return
                    }
                    self.updateTranscript(text)
                case "finished":
                    self.finishSuccessfully()
                    return
                case "error":
                    self.fail(Self.safeServerMessage(payload["message"] as? String))
                    return
                default:
                    self.fail("Dictation returned an unsupported response. Try again.")
                    return
                }
                self.receiveNext(from: task, generation: currentGeneration)
            } catch {
                guard let self, self.generation == currentGeneration, self.socket === task else { return }
                self.fail("The dictation connection closed. Your draft is ready to review.")
            }
        }
    }

    private func updateTranscript(_ text: String) {
        guard text != transcript else { return }
        if text.utf8.count > 64 * 1024 {
            fail("Dictation returned too much text. Your draft is ready to review.")
            return
        }
        transcript = text
        let separator = prefix.isEmpty || prefix.hasSuffix(" ") || prefix.hasSuffix("\n") ? "" : " "
        onDraftUpdate?(prefix + separator + text)
    }

    private func sendFinishIfReady(generation currentGeneration: Int) {
        guard currentGeneration == generation, socketStartSent, finishFramePending,
              !finishFrameSent, let socket else { return }
        finishFrameSent = true
        finishFramePending = false
        Task { @MainActor [weak self] in
            do {
                try await socket.send(.string("{\"type\":\"finish\"}"))
            } catch {
                guard let self, self.generation == currentGeneration else { return }
                self.fail("Could not finish dictation. Your draft is ready to review.")
            }
        }
    }

    private func callPage(_ script: String, arguments: [String: Any] = [:], generation currentGeneration: Int, failure: String) {
        guard currentGeneration == generation, let webView else { return }
        Task { @MainActor [weak self, weak webView] in
            guard let webView else { return }
            do {
                _ = try await webView.callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: .page)
            } catch {
                guard let self, self.generation == currentGeneration else { return }
                self.fail(failure)
            }
        }
    }

    private func finishSuccessfully() {
        finishDeadline?.cancel()
        sessionDeadline?.cancel()
        startupDeadline?.cancel()
        finishDeadline = nil
        sessionDeadline = nil
        startupDeadline = nil
        socket?.cancel(with: .normalClosure, reason: nil)
        socket = nil
        closePage(method: "close")
        generation += 1
        phase = .idle
        prefix = ""
        onDraftUpdate = nil
        api = nil
    }

    private func fail(_ message: String) {
        guard phase.isActive else { return }
        invalidateSession(sendCancel: true)
        generation += 1
        phase = .error(message)
        prefix = ""
        onDraftUpdate = nil
    }

    private func invalidateSession(sendCancel: Bool) {
        finishDeadline?.cancel()
        sessionDeadline?.cancel()
        startupDeadline?.cancel()
        finishDeadline = nil
        sessionDeadline = nil
        startupDeadline = nil
        api = nil
        if let socket {
            if sendCancel {
                socket.send(.string("{\"type\":\"cancel\"}")) { _ in
                    socket.cancel(with: .goingAway, reason: nil)
                }
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(500))
                    socket.cancel(with: .goingAway, reason: nil)
                }
            } else {
                socket.cancel(with: .goingAway, reason: nil)
            }
        }
        socket = nil
        socketStartSent = false
        finishFramePending = false
        finishFrameSent = false
        closePage(method: sendCancel ? "cancel" : "close")
    }

    private func closePage(method: String) {
        guard let webView else { return }
        self.webView = nil
        pageRequest = nil
        pageLoaded = false
        scriptHandler = nil
        webView.stopLoading()
        webView.setMicrophoneCaptureState(.none) {}
        webView.evaluateJavaScript("window.rushdinoDictation?.\(method)()") { _, _ in
            webView.configuration.userContentController.removeScriptMessageHandler(forName: "dictation")
            webView.navigationDelegate = nil
            webView.uiDelegate = nil
        }
    }

    private func safeCapabilityReason(_ reason: String?) -> String {
        guard reason == "Connect OpenAI in Settings and install Codex CLI to use dictation." else {
            return "Dictation is unavailable. Connect OpenAI in Settings and install Codex CLI, then try again."
        }
        return "Connect OpenAI in Settings and install Codex CLI to use dictation."
    }

    private static let microphonePermissionMessage = "Microphone access is off. Allow RushDino in System Settings → Privacy & Security → Microphone, then try again."

    private static func safePageMessage(_ message: String?) -> String {
        switch message {
        case "Allow microphone access in System Settings → Privacy & Security → Microphone.":
            "Microphone access is off. Allow RushDino in System Settings → Privacy & Security → Microphone, then try again."
        case "No microphone is available.":
            "No microphone is available. Connect an input device and try again."
        case "The microphone connection was interrupted. Try again.":
            "The microphone connection was interrupted. Try again."
        case "Could not start the microphone. Check its permission and try again.":
            "Could not start the microphone. Check its permission and try again."
        case "Could not finish dictation. Your draft is ready to review.":
            "Could not finish dictation. Your draft is ready to review."
        case "Could not connect dictation. Try again.":
            "Could not connect dictation. Try again."
        default:
            "Dictation failed. Check microphone permission and your OpenAI connection, then try again."
        }
    }

    private static func safeServerMessage(_ message: String?) -> String {
        if message == "provider error (unavailable): Dictation could not finish the last phrase. Your draft is ready to review." {
            return "Dictation could not finish the last phrase. Your draft is ready to review."
        }
        if message == "Dictation is already in use. Stop the other recording and try again." {
            return "Dictation is already in use. Stop the other recording and try again."
        }
        return "Dictation could not connect to the OpenAI session. Check your connection and try again. Your draft is ready to review."
    }

    private static func encodedFrame(_ payload: [String: String]) throws -> String {
        String(decoding: try JSONSerialization.data(withJSONObject: payload), as: UTF8.self)
    }

    private static func localBaseURL(_ value: String) -> URLComponents? {
        guard var components = URLComponents(string: value),
              components.scheme == "http", components.host == "127.0.0.1",
              let port = components.port, (1...65535).contains(port),
              components.user == nil, components.password == nil,
              components.path.isEmpty || components.path == "/",
              components.query == nil, components.fragment == nil else { return nil }
        components.path = ""
        return components
    }

    private static func endpoint(_ base: URLComponents, path: String, scheme: String? = nil) -> URL? {
        var components = base
        components.scheme = scheme ?? base.scheme
        components.path = path
        components.query = nil
        components.fragment = nil
        return components.url
    }

    private static func isClientURL(_ url: URL?, baseURL: URLComponents?) -> Bool {
        guard let url, let baseURL, let candidate = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return false }
        return candidate.scheme == baseURL.scheme && candidate.host == "127.0.0.1"
            && candidate.port == baseURL.port && candidate.path == "/api/dictation/client"
            && candidate.query == nil && candidate.fragment == nil
    }
}

private final class WeakDictationMessageHandler: NSObject, WKScriptMessageHandler {
    weak var controller: DictationController?
    let generation: Int

    init(controller: DictationController, generation: Int) {
        self.controller = controller
        self.generation = generation
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard JSONSerialization.isValidJSONObject(message.body),
              let data = try? JSONSerialization.data(withJSONObject: message.body) else { return }
        let generation = self.generation
        Task { @MainActor [weak controller] in
            controller?.handlePageMessage(data, generation: generation)
        }
    }
}
