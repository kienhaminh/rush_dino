// Standalone, disposable host for the shared renderer. No RushDino runtime or credentials.
import AppKit
import WebKit

private final class WeakHandler: NSObject, WKScriptMessageHandler {
    weak var owner: Prototype?
    init(_ owner: Prototype) { self.owner = owner }
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        owner?.receive(message)
    }
}

@MainActor
private final class Prototype: NSObject, NSApplicationDelegate, WKNavigationDelegate, WKUIDelegate {
    var window: NSWindow!
    var views: [WKWebView] = []
    var generations: [String] = []
    var lastEvents: [Int] = []
    var states: [String: [String: Any]] = [:]
    var starts: [Date] = []
    var samples: [[String: Any]] = []
    var memory: [[String: Any]] = []
    var rendered = Set<Int>()
    var fallback = Set<Int>()
    var actions = 0
    var dark = false
    var fixture = "dashboard"
    var panelCount = 1
    var smokeStage = "starting"
    var smokePath: String?
    let frames = NSStackView()
    let status = NSTextField(labelWithString: "Preparing panels…")
    let fixturePicker = NSPopUpButton()
    let countPicker = NSPopUpButton()
    let bundleURL = Bundle.main.resourceURL!.appendingPathComponent("OpenUI")
    var panelURL: URL { bundleURL.appendingPathComponent("panel.html") }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        window = NSWindow(contentRect: NSRect(x: 100, y: 100, width: 1120, height: 840), styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        window.title = "RushDino · OpenUI prototype"
        window.minSize = NSSize(width: 500, height: 400)
        let toolbar = NSStackView()
        toolbar.orientation = .horizontal
        toolbar.spacing = 10
        countPicker.addItems(withTitles: ["0 panels", "1 panel", "2 panels"])
        countPicker.selectItem(at: 1)
        countPicker.target = self; countPicker.action = #selector(changeCount)
        fixturePicker.addItems(withTitles: ["dashboard", "long", "invalid", "oversized"])
        fixturePicker.target = self; fixturePicker.action = #selector(changeFixture)
        toolbar.addArrangedSubview(NSTextField(labelWithString: "Trusted fixture prototype"))
        toolbar.addArrangedSubview(countPicker); toolbar.addArrangedSubview(fixturePicker)
        toolbar.addArrangedSubview(NSButton(title: "Remount", target: self, action: #selector(remount)))
        toolbar.addArrangedSubview(NSButton(title: "Toggle theme", target: self, action: #selector(toggleTheme)))
        frames.orientation = .horizontal; frames.distribution = .fillEqually; frames.spacing = 12
        let root = NSStackView(views: [toolbar, frames, status])
        root.orientation = .vertical; root.alignment = .leading; root.spacing = 12
        root.edgeInsets = NSEdgeInsets(top: 16, left: 16, bottom: 16, right: 16)
        root.translatesAutoresizingMaskIntoConstraints = false
        window.contentView!.addSubview(root)
        NSLayoutConstraint.activate([
            root.leadingAnchor.constraint(equalTo: window.contentView!.leadingAnchor), root.trailingAnchor.constraint(equalTo: window.contentView!.trailingAnchor),
            root.topAnchor.constraint(equalTo: window.contentView!.topAnchor), root.bottomAnchor.constraint(equalTo: window.contentView!.bottomAnchor),
            frames.widthAnchor.constraint(equalTo: root.widthAnchor, constant: -32), frames.heightAnchor.constraint(greaterThanOrEqualToConstant: 200),
        ])
        window.makeKeyAndOrderFront(nil); NSApp.activate(ignoringOtherApps: true)
        let args = CommandLine.arguments
        if let index = args.firstIndex(of: "--smoke"), args.indices.contains(index + 1) { smokePath = args[index + 1] }
        if smokePath == nil { mount() }
        else { Task { await smoke() } }
    }

    @objc func changeCount() { panelCount = countPicker.indexOfSelectedItem; mount() }
    @objc func changeFixture() { fixture = fixturePicker.titleOfSelectedItem!; mount() }
    @objc func remount() { mount() }
    @objc func toggleTheme() { dark.toggle(); mount() }

    func mount() {
        for view in views {
            view.stopLoading(); view.navigationDelegate = nil; view.uiDelegate = nil
            view.configuration.userContentController.removeScriptMessageHandler(forName: "panel")
            frames.removeArrangedSubview(view); view.removeFromSuperview()
        }
        views.removeAll(); generations.removeAll(); lastEvents.removeAll(); starts.removeAll(); rendered.removeAll(); fallback.removeAll()
        status.stringValue = panelCount == 0 ? "No panel mounted" : "Preparing panels…"
        for _ in 0..<panelCount {
            let started = Date()
            let config = WKWebViewConfiguration()
            config.websiteDataStore = .nonPersistent()
            config.preferences.tabFocusesLinks = true
            config.userContentController.add(WeakHandler(self), name: "panel")
            let view = WKWebView(frame: .zero, configuration: config)
            view.navigationDelegate = self; view.uiDelegate = self
            views.append(view); generations.append(UUID().uuidString); lastEvents.append(0); starts.append(started)
            frames.addArrangedSubview(view)
            view.loadFileURL(panelURL, allowingReadAccessTo: bundleURL)
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard let index = views.firstIndex(of: webView) else { return }
        status.stringValue = "Page loaded; waiting for render…"
        let mount: [String: Any] = ["protocolVersion": 1, "panelId": "panel-\(index)", "generationId": generations[index], "fixture": fixture, "state": states["panel-\(index)/\(fixture)"] ?? [:], "dark": dark]
        webView.callAsyncJavaScript("window.receivePanel(mount)", arguments: ["mount": mount], in: nil, in: .page) { [weak self] result in
            if case .failure(let error) = result { self?.status.stringValue = "Bridge failed: \(error.localizedDescription)" }
        }
    }

    func receive(_ message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, let view = message.webView, let index = views.firstIndex(of: view),
              view.url?.standardizedFileURL == panelURL.standardizedFileURL,
              let event = message.body as? [String: Any], JSONSerialization.isValidJSONObject(event),
              let data = try? JSONSerialization.data(withJSONObject: event), data.count < 8192,
              event["protocolVersion"] as? Int == 1, event["panelId"] as? String == "panel-\(index)",
              event["generationId"] as? String == generations[index],
              let eventId = event["eventId"] as? Int, eventId > lastEvents[index],
              let type = event["type"] as? String, let body = event["body"] as? [String: Any],
              ["ready", "rendered", "stateChanged", "openEntity", "fallback"].contains(type) else { return }
        lastEvents[index] = eventId
        switch type {
        case "stateChanged":
            if let state = body["state"] as? [String: Any] { states["panel-\(index)/\(fixture)"] = state }
        case "rendered":
            rendered.insert(index)
            var sample = body
            sample["hostMs"] = Date().timeIntervalSince(starts[index]) * 1000
            sample["panelId"] = "panel-\(index)"; samples.append(sample)
            status.stringValue = "Panel ready · \(Int(body["elapsedMs"] as? Double ?? 0)) ms parse + DOM"
        case "fallback": fallback.insert(index); status.stringValue = "Text fallback shown"
        case "openEntity":
            if body["entityId"] as? String == "sample-project" { actions += 1; status.stringValue = "Host accepted: sample project (prototype navigation only)" }
        default: break
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        decisionHandler(navigationAction.targetFrame?.isMainFrame == true && navigationAction.navigationType == .other && navigationAction.request.url?.standardizedFileURL == panelURL.standardizedFileURL ? .allow : .cancel)
    }
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { nil }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { status.stringValue = "Renderer stopped. Remount to recover. Project snapshot: 12 tasks, 8 complete." }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { status.stringValue = "Navigation failed: \(error.localizedDescription)" }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { status.stringValue = "Load failed: \(error.localizedDescription)" }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func waitFor(_ condition: () -> Bool) async throws {
        for _ in 0..<400 {
            if condition() { return }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        throw NSError(domain: "OpenUIPrototype", code: 1, userInfo: [NSLocalizedDescriptionKey: "Timed out at \(smokeStage): \(status.stringValue)"])
    }
    func js(_ expression: String, index: Int = 0) async throws -> Any? {
        try await views[index].evaluateJavaScript(expression)
    }
    func require(_ condition: Bool, _ message: String) throws {
        if !condition { throw NSError(domain: "OpenUIPrototype", code: 2, userInfo: [NSLocalizedDescriptionKey: message]) }
    }
    func snapshot(_ name: String) async throws {
        guard window.occlusionState.contains(.visible) else { return }
        let configuration = WKSnapshotConfiguration()
        configuration.afterScreenUpdates = false
        let image = try await views[0].takeSnapshot(configuration: configuration)
        guard let tiff = image.tiffRepresentation, let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) else { return }
        try png.write(to: URL(fileURLWithPath: smokePath!).deletingLastPathComponent().appendingPathComponent(name))
    }
    func recordMemory(_ label: String) {
        let process = Process(); let pipe = Pipe()
        process.executableURL = URL(fileURLWithPath: "/bin/ps"); process.arguments = ["-axo", "pid=,ppid=,rss=,pcpu=,comm="]
        process.standardOutput = pipe
        do {
            try process.run()
            let data = pipe.fileHandleForReading.readDataToEndOfFile(); process.waitUntilExit()
            let lines = String(decoding: data, as: UTF8.self).split(separator: "\n").filter { $0.contains("WebKit") || $0.contains("RushDinoOpenUI") }.map(String.init)
            memory.append(["stage": label, "processes": lines, "hostPID": ProcessInfo.processInfo.processIdentifier])
        } catch { memory.append(["stage": label, "error": error.localizedDescription]) }
    }
    func smoke() async {
        var result: [String: Any] = ["platform": ProcessInfo.processInfo.operatingSystemVersionString, "hostPID": ProcessInfo.processInfo.processIdentifier]
        do {
            recordMemory("zero-before")
            smokeStage = "initial render"
            mount(); try await waitFor { rendered.count == 1 }
            try require(try await js("document.querySelector('h1').textContent") as? String == "Project snapshot", "Snapshot title missing")
            _ = try await js("document.querySelector('select').value='Pending'; document.querySelector('select').dispatchEvent(new Event('change',{bubbles:true})); document.querySelector('input').click(); document.querySelector('button').click()")
            try await waitFor { actions == 1 && !states.isEmpty }
            mount(); try await waitFor { rendered.count == 1 }
            try require(try await js("document.querySelector('input').checked && document.querySelector('select').value === 'Pending' && document.querySelectorAll('tbody tr').length === 2") as? Bool == true, "Remount lost local state")
            try await snapshot("native-dashboard.png"); recordMemory("one-panel")
            for cycle in 0..<20 {
                smokeStage = "remount \(cycle + 1)"
                panelCount = 0; mount()
                try await Task.sleep(nanoseconds: 100_000_000)
                panelCount = 1; mount(); try await waitFor { rendered.count == 1 }
            }
            recordMemory("after-20-remounts")
            smokeStage = "two panels"
            panelCount = 2; dark = true; mount(); try await waitFor { rendered.count == 2 }
            try require(try await js("!document.querySelector('input').checked", index: 1) as? Bool == true, "State leaked into a different panel")
            try await snapshot("native-dark.png"); recordMemory("two-panels")
            smokeStage = "long panel"
            panelCount = 1; fixture = "long"; mount(); try await waitFor { rendered.count == 1 }
            try require(try await js("document.querySelectorAll('tbody tr').length") as? Int == 200, "Long table lost rows")
            _ = try await js("document.querySelector('input').scrollIntoView(); true")
            try require(try await js("document.querySelector('input').getBoundingClientRect().bottom <= innerHeight") as? Bool == true, "Bottom control unreachable")
            for invalid in ["invalid", "oversized"] {
                smokeStage = invalid
                fixture = invalid; mount(); try await waitFor { fallback.count == 1 }
                try require(try await js("document.querySelector('[role=alert]').textContent.includes('12 tasks')") as? Bool == true, "Missing text fallback")
            }
            smokeStage = "bridge rejection"
            fixture = "dashboard"; mount(); try await waitFor { rendered.count == 1 }
            _ = try await js("window.webkit.messageHandlers.panel.postMessage({protocolVersion:1,panelId:'panel-0',generationId:'stale',eventId:999,type:'openEntity',body:{entityId:'sample-project'}}); true")
            try await Task.sleep(nanoseconds: 100_000_000)
            try require(actions == 1, "Stale bridge action admitted")
            states.removeAll(); mount(); try await waitFor { rendered.count == 1 }
            try require(try await js("!document.querySelector('input').checked && document.querySelector('select').value === 'All'") as? Bool == true, "Reset did not clear state")
            panelCount = 0; mount(); try await Task.sleep(nanoseconds: 2_000_000_000)
            recordMemory("zero-after")
            result["passed"] = true
        } catch {
            result["passed"] = false; result["error"] = error.localizedDescription
        }
        result["samples"] = samples; result["memory"] = memory
        result["memoryNote"] = "Raw process snapshots include ALL WebKit processes. Attribute only newly appearing PIDs; RSS is not private footprint."
        do {
            let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
            try data.write(to: URL(fileURLWithPath: smokePath!))
        } catch { NSLog("Cannot save prototype evidence: %@", error.localizedDescription) }
        NSApp.terminate(nil)
    }
}

@main
private struct Main {
    @MainActor
    static func main() {
        let app = NSApplication.shared
        let delegate = Prototype()
        app.delegate = delegate
        app.run()
        withExtendedLifetime(delegate) {}
    }
}
