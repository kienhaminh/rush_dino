import AppKit
import Foundation
import RushDinoCore
import SwiftUI
import WebKit

/// Publishes a sample Studio to a real server, approves its network domain,
/// opens it in the production Studio page and checks the sandbox from inside
/// the frame. Writes `RUSHDINO_STUDIO_SMOKE_ARTIFACT` and a frame snapshot.
///
/// Failure modes this guards:
/// - the scheme handler does not serve the revision, or scripts do not run;
/// - the frame runs in a real origin, with storage or cookies;
/// - a fetch to the API or to a host outside the approved set leaves the frame;
/// - the approved host is not in the frame's policy;
/// - the frame navigates or opens a window away from its revision.
@MainActor
func studioRoundTrip() async throws {
    let backend = try await BackendProcess.start()
    defer { backend.stop() }
    let api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
    let id = "smoke-studio"
    let approvedHost = "cdn.jsdelivr.net"
    try await api.postJSON("/api/studios/\(id)/revisions", body: .object(["files": .object(
        studioSmokeBundle(apiBase: backend.baseURL, approvedHost: approvedHost).mapValues(JSONValue.string)
    )]))

    let store = AppStore()
    store.launching = false
    store.api = api
    store.selection = .workspace(.studios)
    await store.studios.loadList(api: api)
    guard store.studios.list.first?.awaitingApproval == true else {
        throw APIError(message: "studio smoke: the first revision should wait for approval")
    }
    await store.studios.open(id, api: api)
    guard let pending = store.studios.detail?.pendingRevision,
          pending.requestedDomains(beyond: store.studios.detail!.approvedPermissions) == [approvedHost],
          store.studios.entryAddress == nil else {
        throw APIError(message: "studio smoke: the approval banner state is wrong")
    }
    await store.studios.decide(pending, approve: true, api: api)
    guard let entry = store.studios.entryAddress, entry.revision == 1, store.studios.error == nil else {
        throw APIError(message: "studio smoke: approval did not activate revision 1 (\(store.studios.error ?? "no error"))")
    }

    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 1100, height: 720),
        styleMask: [.titled, .closable],
        backing: .buffered,
        defer: false
    )
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: StudiosView(store: store).controlKit())
    window.center()
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
    defer { window.close() }

    var frame: WKWebView?
    try await studioSmokeWait(timeout: 10, "the Studio frame did not mount") {
        frame = studioSmokeFindWebView(in: window.contentView)
        return frame != nil
    }
    guard let frame else { return }
    var report: [String: Any] = [:]
    try await studioSmokeWait(timeout: 15, "the Studio script did not report") {
        report = (try? await frame.evaluateJavaScript("window.studioSmoke ?? null")) as? [String: Any] ?? [:]
        return report["done"] as? Bool == true
    }
    let violations = Set(report["violations"] as? [String] ?? [])
    let checks: [(String, Bool)] = [
        ("inline and file scripts ran", report["inline"] as? Bool == true && report["file"] as? Bool == true),
        ("stylesheet applied", report["styled"] as? Bool == true),
        ("opaque origin", report["origin"] as? String == "null"),
        ("no storage", report["storage"] as? String == "blocked"),
        ("no cookies", report["cookies"] as? String == "blocked"),
        ("API fetch blocked", report["api"] as? String == "blocked" && violations.contains { $0.hasPrefix("connect-src \(backend.baseURL)") }),
        ("unapproved host blocked", report["outside"] as? String == "blocked" && violations.contains { $0.hasPrefix("connect-src https://example.com") }),
        ("approved host allowed by policy", !violations.contains { $0.contains(approvedHost) }),
        ("window.open refused", report["popup"] as? String == "refused"),
        ("other revision refused", report["otherRevision"] as? String == "blocked"),
    ]
    let failed = checks.filter { !$0.1 }.map(\.0)
    if failed.isEmpty {
        _ = try? await frame.evaluateJavaScript("location.href = 'https://example.com/'")
        try await Task.sleep(for: .milliseconds(500))
    }
    let stayed = frame.url.flatMap(StudioAddress.init(url:)).map { $0.isSameRevision(as: entry) } == true
    let allFailed = failed + (stayed ? [] : ["navigation stayed in the revision"])

    let policy = try await api.getStudioFile(entry).contentSecurityPolicy ?? ""
    let artifact = try await writeStudioSmokeArtifact(
        frame: frame, report: report, checks: checks + [("navigation stayed in the revision", stayed)], policy: policy
    )
    guard allFailed.isEmpty else {
        throw APIError(message: "studio smoke: \(allFailed.joined(separator: ", ")); report \(report)")
    }
    print("smoke: Studio rendered in WKWebView, scripts ran in an opaque origin, network outside \(approvedHost) was blocked; artifact \(artifact.path)")
}

private func studioSmokeBundle(apiBase: String, approvedHost: String) -> [String: String] {
    let manifest = """
        {"schema": 1, "name": "Smoke studio", "description": "Checks the native sandbox",
         "entry": "index.html", "permissions": {"network": ["\(approvedHost)"]}}
        """
    let index = """
        <!doctype html>
        <html><head><meta charset="utf-8"><link rel="stylesheet" href="style.css"></head>
        <body><h1>Smoke studio</h1><p id="status">Running checks…</p>
        <script>window.studioSmoke = { inline: true, violations: [] };
        document.addEventListener('securitypolicyviolation', (event) => {
          window.studioSmoke.violations.push(event.effectiveDirective + ' ' + event.blockedURI.replace(/\\/$/, ''));
        });</script>
        <script src="app.js"></script></body></html>
        """
    let style = "body { font: 15px -apple-system; margin: 32px; } h1 { color: rgb(71, 73, 183); }"
    let app = """
        const report = window.studioSmoke;
        report.file = true;
        report.origin = self.origin;
        report.styled = getComputedStyle(document.querySelector('h1')).color === 'rgb(71, 73, 183)';
        try { localStorage.setItem('x', '1'); report.storage = 'available'; } catch { report.storage = 'blocked'; }
        try { document.cookie = 'x=1'; report.cookies = document.cookie.includes('x=1') ? 'available' : 'blocked'; }
        catch { report.cookies = 'blocked'; }
        report.popup = window.open('https://example.com/') ? 'opened' : 'refused';
        const attempt = (url) => fetch(url).then(() => 'reached', () => 'blocked');
        Promise.all([
          attempt('\(apiBase)/api/studios'),
          attempt('https://example.com/data'),
          attempt('https://\(approvedHost)/npm/smoke'),
          attempt('rushdino-studio://smoke-studio/2/app.js'),
        ]).then(([api, outside, approved, otherRevision]) => {
          Object.assign(report, { api, outside, approved, otherRevision });
          setTimeout(() => {
            report.done = true;
            document.getElementById('status').textContent = 'Scripts ran. Blocked: ' + report.violations.length + ' requests.';
          }, 200);
        });
        """
    return ["studio.json": manifest, "index.html": index, "style.css": style, "app.js": app]
}

@MainActor
private func studioSmokeWait(timeout: TimeInterval, _ failure: String, until predicate: @MainActor () async -> Bool) async throws {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if await predicate() { return }
        try await Task.sleep(for: .milliseconds(100))
    }
    throw APIError(message: "studio smoke: \(failure)")
}

@MainActor
private func studioSmokeFindWebView(in view: NSView?) -> WKWebView? {
    guard let view else { return nil }
    if let webView = view as? WKWebView { return webView }
    for child in view.subviews {
        if let webView = studioSmokeFindWebView(in: child) { return webView }
    }
    return nil
}

@MainActor
private func writeStudioSmokeArtifact(
    frame: WKWebView, report: [String: Any], checks: [(String, Bool)], policy: String
) async throws -> URL {
    let path = ProcessInfo.processInfo.environment["RUSHDINO_STUDIO_SMOKE_ARTIFACT"] ?? "dist/studio-smoke/results.json"
    let url = URL(fileURLWithPath: path)
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    let image = try await frame.takeSnapshot(configuration: nil)
    if let tiff = image.tiffRepresentation, let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
        try png.write(to: url.deletingLastPathComponent().appendingPathComponent("frame.png"))
    }
    let artifact: [String: Any] = [
        "status": checks.allSatisfy(\.1) ? "passed" : "failed",
        "frameURL": frame.url?.absoluteString ?? "",
        "policy": policy,
        "checks": Dictionary(uniqueKeysWithValues: checks.map { ($0.0, $0.1) }),
        "report": report,
    ]
    let data = try JSONSerialization.data(withJSONObject: artifact, options: [.prettyPrinted, .sortedKeys])
    try data.write(to: url)
    return url
}
