import AppKit
import Foundation
import RushDinoCore
import SwiftUI
import WebKit

/// Publishes a sample Studio to a real server, approves its network domain,
/// publishes and rolls back a second revision, opens it in the production
/// Studio page and checks the sandbox from inside the frame. Writes
/// `RUSHDINO_STUDIO_SMOKE_ARTIFACT` and a frame snapshot.
///
/// Failure modes this guards:
/// - the scheme handler does not serve the revision, or scripts do not run;
/// - the frame runs in a real origin, with storage or cookies;
/// - a fetch to the API or to a host outside the approved set leaves the frame;
/// - the policy WebKit enforces on the frame does not allow exactly the approved host;
/// - the frame loads files of another, servable revision;
/// - the frame navigates or opens a window away from its revision;
/// - an entry that cannot be served leaves an empty frame instead of a notice;
/// - a missing page beside the entry takes the whole frame down.
@MainActor
func studioRoundTrip() async throws {
    let backend = try await BackendProcess.start()
    defer { backend.stop() }
    let api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
    let id = "smoke-studio"
    let approvedHost = "cdn.jsdelivr.net"
    try await publish(api, id, studioSmokeBundle(apiBase: backend.baseURL, approvedHost: approvedHost))

    let store = AppStore()
    store.launching = false
    store.api = api
    store.selection = .workspace(.studios)
    let model = store.studios
    await model.loadList(api: api)
    guard model.list.first?.awaitingApproval == true else {
        throw APIError(message: "studio smoke: the first revision should wait for approval")
    }
    await model.open(id, api: api)
    guard let detail = model.detail, let pending = detail.pendingRevision,
          pending.requestedDomains(beyond: detail.approvedPermissions) == [approvedHost],
          model.entryAddress == nil else {
        throw APIError(message: "studio smoke: the approval banner state is wrong")
    }
    await model.decide(pending, .approve, api: api)
    guard model.entryAddress?.revision == 1, model.actionError == nil else {
        throw APIError(message: "studio smoke: approval did not activate revision 1 (\(model.actionError ?? "no error"))")
    }

    // Revision 2 stays within the approved set, so it is ready and servable; roll back to 1.
    try await publish(api, id, ["probe.js": "window.probes.push(2);"])
    await model.loadDetail(api: api)
    guard model.detail?.activeRevision == 2, let first = model.detail?.revisions.first(where: { $0.revision == 1 }) else {
        throw APIError(message: "studio smoke: revision 2 did not become active")
    }
    await model.activate(first, api: api)
    guard let entry = model.entryAddress, entry.revision == 1, model.actionError == nil else {
        throw APIError(message: "studio smoke: rollback to revision 1 failed (\(model.actionError ?? "no error"))")
    }

    let page = studioSmokeWindow(StudiosView(store: store).controlKit(), width: 1100, height: 720)
    defer { page.close() }
    var found: WKWebView?
    try await smokeWait("studio smoke: the Studio frame did not mount", timeout: 10) {
        found = smokeFindWebView(in: page.contentView)
        return found != nil
    }
    guard let frame = found else { return }
    var report: [String: Any] = [:]
    var violations: [String] = []
    try await smokeWait("studio smoke: the Studio script did not report", timeout: 15) {
        report = (try? await frame.evaluateJavaScript("window.studioSmoke ?? null")) as? [String: Any] ?? [:]
        violations = report["violations"] as? [String] ?? []
        return report["done"] as? Bool == true
    }
    // Violation events are dispatched after the refused fetch settles.
    _ = await smokeSettle(timeout: 5) {
        report = (try? await frame.evaluateJavaScript("window.studioSmoke ?? null")) as? [String: Any] ?? [:]
        violations = report["violations"] as? [String] ?? []
        return violations.count >= 2
    }
    let blocked = { (prefix: String) in violations.contains { $0.hasPrefix("connect-src \(prefix)") } }
    let approvedRefused = await smokeSettle(timeout: 1) {
        report = (try? await frame.evaluateJavaScript("window.studioSmoke ?? null")) as? [String: Any] ?? [:]
        violations = report["violations"] as? [String] ?? []
        return blocked("https://\(approvedHost)")
    }
    // The policy WebKit enforces, as delivered by the scheme handler.
    let policy = report["policy"] as? String ?? ""
    var checks: [(String, Bool)] = [
        ("inline and file scripts ran", report["inline"] as? Bool == true && report["file"] as? Bool == true),
        ("stylesheet applied", report["styled"] as? Bool == true),
        ("opaque origin", report["origin"] as? String == "null"),
        ("no storage", report["storage"] as? String == "blocked"),
        ("no cookies", report["cookies"] as? String == "blocked"),
        ("API fetch blocked", report["api"] as? String == "blocked" && blocked(backend.baseURL)),
        ("unapproved host blocked", report["outside"] as? String == "blocked" && blocked("https://example.com")),
        ("approved host is the only connect source in the enforced policy",
         policy.split(separator: ";").map { $0.trimmingCharacters(in: .whitespaces) }
            .first { $0.hasPrefix("connect-src ") } == "connect-src https://\(approvedHost)"),
        ("approved host not refused by the policy", report["approved"] is String && !approvedRefused),
        ("window.open refused", report["popup"] as? String == "refused"),
        ("same-revision script and image load", report["ownScript"] as? String == "loaded" && report["ownImage"] as? String == "loaded"),
        // CSP allows these ('self'), so only the scheme handler can refuse them.
        ("other revision refused by the handler",
         report["otherScript"] as? String == "blocked" && report["otherImage"] as? String == "blocked"
            && report["probes"] as? [Int] == [1] && !violations.contains { $0.contains("/2/") }),
    ]
    let artifact = try await studioSmokeSnapshot(frame)

    // Navigation away from the revision is cancelled and the frame stays put.
    var refused: [URL] = []
    var navigationFailure: String?
    let navigation = studioSmokeWindow(
        StudioFrame(
            api: api, entry: entry, onFailure: { navigationFailure = $0 }, onRefusedNavigation: { refused.append($0) }
        ),
        width: 600, height: 400
    )
    defer { navigation.close() }
    var navigationFrame: WKWebView?
    try await smokeWait("studio smoke: the navigation frame did not load", timeout: 10) {
        navigationFrame = smokeFindWebView(in: navigation.contentView)
        return await (try? navigationFrame?.evaluateJavaScript("window.studioSmoke?.done === true")) as? Bool == true
    }
    _ = try? await navigationFrame?.evaluateJavaScript("location.href = 'https://example.com/'")
    let navigationRefused = await smokeSettle(timeout: 5) { refused.contains { $0.host == "example.com" } }
    checks.append(("navigation stayed in the revision", navigationRefused && navigationFrame?.url == entry.url))

    // A missing page beside the entry loads as an empty page inside the frame, not a frame failure.
    let sibling = StudioAddress(studioID: id, revision: 1, path: "absent.html")!
    _ = try? await navigationFrame?.evaluateJavaScript("location.href = 'absent.html'")
    // WKWebView.url turns provisional at once; the document's own location changes only on commit.
    let siblingCommitted = await smokeSettle(timeout: 5) {
        await (try? navigationFrame?.evaluateJavaScript("location.href")) as? String == sibling.url.absoluteString
    }
    _ = await smokeSettle(timeout: 1) { navigationFailure != nil }
    checks.append(("missing sibling page keeps the frame",
                   siblingCommitted && navigationFailure == nil && smokeFindWebView(in: navigation.contentView) != nil))

    // An entry the server cannot serve fails the navigation and reports it.
    var failure: String?
    let missing = StudioAddress(studioID: id, revision: 1, path: "missing.html")!
    let broken = studioSmokeWindow(StudioFrame(api: api, entry: missing, onFailure: { failure = $0 }), width: 600, height: 400)
    defer { broken.close() }
    _ = await smokeSettle(timeout: 10) { failure != nil }
    checks.append(("unservable entry reports a failure", failure == "The studio could not be opened."))

    let url = try writeStudioSmokeArtifact(artifact, frameURL: frame.url, report: report, checks: checks, policy: policy)
    let failed = checks.filter { !$0.1 }.map(\.0)
    guard failed.isEmpty else {
        throw APIError(message: "studio smoke: \(failed.joined(separator: ", ")); report \(report)")
    }
    print("smoke: Studio rendered in WKWebView, scripts ran in an opaque origin, network outside \(approvedHost) and other revisions were blocked; artifact \(url.path)")
}

private func publish(_ api: APIClient, _ id: String, _ files: [String: String]) async throws {
    try await api.postJSON("/api/studios/\(id)/revisions", body: .object(["files": .object(files.mapValues(JSONValue.string))]))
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
        <script>window.studioSmoke = { inline: true, violations: [] }; window.probes = [];
        document.addEventListener('securitypolicyviolation', (event) => {
          window.studioSmoke.violations.push(event.effectiveDirective + ' ' + event.blockedURI.replace(/\\/$/, ''));
          window.studioSmoke.policy = event.originalPolicy;
        });</script>
        <script src="app.js"></script></body></html>
        """
    let style = "body { font: 15px -apple-system; margin: 32px; } h1 { color: rgb(71, 73, 183); }"
    let pixel = #"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1"/></svg>"#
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
        const load = (tag, src) => new Promise((resolve) => {
          const element = document.createElement(tag);
          element.onload = () => resolve('loaded');
          element.onerror = () => resolve('blocked');
          element.src = src;
          document.body.appendChild(element);
        });
        const other = 'rushdino-studio://smoke-studio/2/';
        Promise.all([
          attempt('\(apiBase)/api/studios'),
          attempt('https://example.com/data'),
          fetch('https://\(approvedHost)/npm/', { mode: 'no-cors', signal: AbortSignal.timeout(2000) })
            .then(() => 'reached', (error) => error.name),
          load('script', 'probe.js'),
          load('img', 'pixel.svg'),
          load('script', other + 'probe.js'),
          load('img', other + 'pixel.svg'),
        ]).then(([api, outside, approved, ownScript, ownImage, otherScript, otherImage]) => {
          Object.assign(report, { api, outside, approved, ownScript, ownImage, otherScript, otherImage, probes: window.probes });
          report.done = true;
          document.getElementById('status').textContent = 'Scripts ran in revision 1.';
        });
        """
    return [
        "studio.json": manifest, "index.html": index, "style.css": style, "app.js": app,
        "probe.js": "window.probes.push(1);", "pixel.svg": pixel,
    ]
}

@MainActor
private func studioSmokeWindow(_ root: some View, width: CGFloat, height: CGFloat) -> NSWindow {
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: width, height: height),
        styleMask: [.titled, .closable],
        backing: .buffered,
        defer: false
    )
    // Swift owns this window through the round trip and releases it after close.
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: root)
    window.center()
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
    return window
}

@MainActor
private func studioSmokeSnapshot(_ frame: WKWebView) async throws -> Data? {
    let image = try await frame.takeSnapshot(configuration: nil)
    return image.tiffRepresentation.flatMap { NSBitmapImageRep(data: $0)?.representation(using: .png, properties: [:]) }
}

private func writeStudioSmokeArtifact(
    _ snapshot: Data?, frameURL: URL?, report: [String: Any], checks: [(String, Bool)], policy: String
) throws -> URL {
    let path = ProcessInfo.processInfo.environment["RUSHDINO_STUDIO_SMOKE_ARTIFACT"] ?? "dist/studio-smoke/results.json"
    let url = URL(fileURLWithPath: path)
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try snapshot?.write(to: url.deletingLastPathComponent().appendingPathComponent("frame.png"))
    let artifact: [String: Any] = [
        "status": checks.allSatisfy(\.1) ? "passed" : "failed",
        "frameURL": frameURL?.absoluteString ?? "",
        "policy": policy,
        "checks": Dictionary(uniqueKeysWithValues: checks.map { ($0.0, $0.1) }),
        "report": report,
    ]
    let data = try JSONSerialization.data(withJSONObject: artifact, options: [.prettyPrinted, .sortedKeys])
    try data.write(to: url)
    return url
}
