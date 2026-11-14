import AppKit
import Foundation
import RushDinoCore

/// Headless `--smoke` check: boot the server, make a signed request, open
/// conversation notifications, and exit 0 on success.
enum SmokeTest {
    @MainActor
    static func runAndExit() -> Never {
        let environment = ProcessInfo.processInfo.environment
        if environment["RUSHDINO_HERD_ARTIFACT_DIR"] == nil && environment["RUSHDINO_PAGES_ARTIFACT_DIR"] == nil
            && environment["RUSHDINO_PROMPT_CACHE_ARTIFACT"] == nil
            && environment["RUSHDINO_WINDOW_CHROME_ARTIFACT_DIR"] == nil
            && environment["RUSHDINO_RETENTION_ARTIFACT_DIR"] == nil
            && environment["RUSHDINO_SCROLLER_ARTIFACT_DIR"] == nil {
            Task.detached { exit(await run()) }
            dispatchMain()
        }
        let app = NSApplication.shared
        let interactive = environment["RUSHDINO_WINDOW_CHROME_ARTIFACT_DIR"] != nil || environment["RUSHDINO_SCROLLER_ARTIFACT_DIR"] != nil
        app.setActivationPolicy(interactive ? .regular : .prohibited)
        if interactive { app.finishLaunching() }
        Task.detached { exit(await run()) }
        app.run()
        fatalError("Smoke application stopped before completion")
    }

    private static func run() async -> Int32 {
        var backend: BackendProcess?
        defer { backend?.stop() }
        do {
            if CommandLine.arguments.contains("--pages-only") {
                guard ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] != nil else {
                    throw APIError(message: "pages: RUSHDINO_PAGES_ARTIFACT_DIR is required")
                }
                try await renderPages()
                return 0
            }
            if ProcessInfo.processInfo.environment["RUSHDINO_SCROLLER_ARTIFACT_DIR"] != nil {
                try await scrollerRoundTrip()
                return 0
            }
            if ProcessInfo.processInfo.environment["RUSHDINO_WINDOW_CHROME_ARTIFACT_DIR"] != nil {
                try await windowChromeRoundTrip()
                return 0
            }
            if ProcessInfo.processInfo.environment["RUSHDINO_PROMPT_CACHE_ARTIFACT"] != nil {
                try await renderPromptCacheArtifact()
                return 0
            }
            if ProcessInfo.processInfo.environment["RUSHDINO_RETENTION_ARTIFACT_DIR"] != nil {
                try await renderEpochRetentionArtifact()
                return 0
            }
            backend = try await BackendProcess.start()
            guard let backend else { return 1 }
            print("smoke: server healthy at \(backend.baseURL)")
            let api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
            // Auth must be enforced: an unsigned request is rejected...
            let unsigned = try await URLSession.shared.data(from: URL(string: backend.baseURL + "/api/profiles")!)
            let unsignedStatus = (unsigned.1 as? HTTPURLResponse)?.statusCode ?? 0
            guard unsignedStatus == 401 else {
                throw APIError(message: "expected 401 for unsigned request, got \(unsignedStatus)")
            }
            // ...and a signed one is accepted (this path needs no provider).
            _ = try await api.getJSON("/api/profiles")
            print("smoke: unsigned → 401, signed GET /api/profiles ok")
            // Main requires OpenAI even when a test only reads engine-owned state.
            // The closed endpoint keeps stop/failure checks offline and deterministic.
            let profile = try await api.createProfile(ProfileDraft(
                name: "Smoke Main", providerKind: .openai, defaultModel: "gpt-6.1-terra",
                baseURL: "http://127.0.0.1:9/v1", apiKey: "sk-smoke"
            ))
            guard let profileID = profile["id"]?.stringValue else {
                throw APIError(message: "smoke: Main profile has no id")
            }
            try await api.setChatModelChoice(profileID: profileID, model: "gpt-6.1-terra")
            let snapshot = try await api.conversationUpdates("desktop")
            guard snapshot.kind == .snapshot else { throw APIError(message: "chat: expected snapshot") }
            try await firstConversationChange(api)
            let delta = try await api.conversationUpdates("desktop", cursor: snapshot.cursor)
            guard delta.kind == .delta else { throw APIError(message: "chat: expected delta") }
            print("smoke: authenticated SSE initial hint and HTTP snapshot/delta ok")
            if CommandLine.arguments.contains("--chat-transport-only") {
                try await chatTransportRoundTrip(api)
                return 0
            }
            try await herdRoundTrip(api)
            try await chatControlsRoundTrip(api)
            try await settingsRoundTrip(api)
            try await autonomyRoundTrip(api)
            try await tokenAnalyticsRoundTrip(api)
            try await machineRoundTrip(api)
            try await launchRoundTrip()
            try await renderPages()
            try await api.deleteProfile(id: profileID)
            return 0
        } catch {
            print("smoke: FAILED: \(error.localizedDescription)")
            return 1
        }
    }
}

/// Drives the chat screen's Stop and New Chat calls against a real run: a
/// profile pointed at a closed port gets a run accepted, the
/// run is aborted (twice, a finished run must still accept it) and waited to
/// a terminal state, then the desktop conversation resets to empty history.
@MainActor
private func chatControlsRoundTrip(_ api: APIClient) async throws {
    let desktop = ConversationSelection.desktopDefaultID
    let profile = try await api.createProfile(ProfileDraft(
        name: "Smoke chat", providerKind: .openai, defaultModel: "smoke", baseURL: "http://127.0.0.1:9/v1",
        apiKey: "sk-smoke"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "chat: profile has no id") }

    let feed = ConversationFeed(api: api, conversationID: desktop)
    defer { feed.stop() }
    await feed.refresh()
    feed.start()
    let accepted = try await api.submitChat("stop me", conversationID: desktop)
    feed.observeAdmission(accepted)
    let runID = accepted.id
    let deadline = Date().addingTimeInterval(10)
    while !feed.messages.contains(where: { $0.role == .user && $0.content == "stop me" }), Date() < deadline {
        try await Task.sleep(for: .milliseconds(20))
    }
    guard feed.messages.contains(where: { $0.role == .user && $0.content == "stop me" }) else {
        throw APIError(message: "chat: admitted message missing from SSE-reconciled history")
    }
    let runPath = "/api/runs/\(APIClient.pathSegment(runID))"
    for _ in 0..<2 {
        let run = try await api.send("POST", "\(runPath)/abort")
        guard run["id"]?.stringValue == runID else { throw APIError(message: "chat: abort returned \(run)") }
    }
    let finished = try await api.getJSON("\(runPath)/wait?timeoutMs=10000&requireTerminal=true")
    let state = finished["state"]?.stringValue ?? "?"
    guard ["aborted", "failed", "completed"].contains(state) else {
        throw APIError(message: "chat: run not terminal after abort (\(state))")
    }
    print("smoke: chat stop ok (run \(runID) \(state))")
    try await traceRoundTrip(api, conversationID: desktop)

    guard try await !api.getConversation(desktop).messages.isEmpty else {
        throw APIError(message: "chat: sent message missing from history before reset")
    }
    try await api.send("POST", "/api/sessions/\(APIClient.pathSegment(desktop))/reset")
    let remaining = try await api.getConversation(desktop).messages.count
    guard remaining == 0 else { throw APIError(message: "chat: new chat left \(remaining) messages") }
    print("smoke: chat new-chat reset ok")

    // The chat's cards read the questions waiting for the user.
    let waiting = try await api.getJSON("/api/input-requests")
    guard let questions = waiting["items"]?.arrayValue else {
        throw APIError(message: "chat: the waiting questions have no items")
    }
    print("smoke: waiting questions ok (\(questions.count) waiting)")

    for range in MetricsRange.allCases {
        let report = try await api.getMetrics(range: range, tzOffsetMinutes: TimeZone.current.secondsFromGMT() / 60)
        guard !report.timeline.isEmpty else {
            throw APIError(message: "metrics: \(range.rawValue) report is empty")
        }
    }
    print("smoke: metrics report ok")
    try await api.deleteProfile(id: profileID)
}

/// Drives the Settings screen's mutations against the live server and checks
/// the persisted result, including the owner-only mode of `credentials.toml`.
private func settingsRoundTrip(_ api: APIClient) async throws {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "settings: \(message)") }
    }
    func profileKey(_ id: String) async throws -> String? {
        try await api.credentials()["profiles"]?[id]?["api_key"]?.stringValue
    }

    for days in [45, 0] {
        try await api.setEpochRetentionDays(days)
        let saved = try await api.getJSON("/api/config")
        try check(saved["prompt"]?["epoch_retention_days"]?.intValue == days, "epoch retention did not persist")
    }
    print("smoke: settings custom epoch retention and keep forever ok")
    try await epochRetentionRoundTrip(api)

    let created = try await api.createProfile(ProfileDraft(
        name: "Smoke", providerKind: .anthropic, defaultModel: "claude-sonnet-5", apiKey: "sk-smoke"
    ))
    guard let id = created["id"]?.stringValue else { throw APIError(message: "settings: create returned no id") }
    try check(try await profileKey(id) == "***", "created profile key not stored")


    var draft = ProfileDraft(profile: created)
    draft.name = "Smoke renamed"
    try await api.updateProfile(id: id, draft)
    let renamed = try await api.getJSON("/api/profiles").arrayValue?.first { $0["id"]?.stringValue == id }
    try check(renamed?["name"]?.stringValue == "Smoke renamed", "rename not saved")
    try check(try await profileKey(id) == "***", "update without a key cleared the stored key")
    let models = try await api.profileModels(id: id)
    print("smoke: settings profile create/default/update ok (\(models.count) catalog models)")

    // Editing must keep a profile's auth method (an OAuth profile has no key).
    let oauth = try await api.send("POST", "/api/profiles", body: .object([
        "name": .string("Smoke OAuth"), "provider_kind": .string("anthropic"),
        "auth_method": .string("oauth"), "default_model": .string("claude-sonnet-5"),
    ]))
    guard let oauthID = oauth["id"]?.stringValue else { throw APIError(message: "settings: oauth create returned no id") }
    var oauthDraft = ProfileDraft(profile: oauth)
    oauthDraft.name = "Smoke OAuth renamed"
    try await api.updateProfile(id: oauthID, oauthDraft)
    let oauthSaved = try await api.getJSON("/api/profiles").arrayValue?.first { $0["id"]?.stringValue == oauthID }
    try check(oauthSaved?["auth_method"]?.stringValue == "oauth", "update changed the oauth profile's auth method")
    try await api.deleteProfile(id: oauthID)
    print("smoke: settings oauth profile keeps auth method ok")

    try await api.setCredential(.braveAPIKey, value: "brave-smoke")
    try check(try await api.credentials()["brave_api_key"]?.stringValue == "***", "credential not stored")
    try await api.setCredential(.braveAPIKey, value: nil)
    try check(try await api.credentials()["brave_api_key"]?.stringValue == nil, "credential not cleared")

    try await api.setCredential(.openaiAPIKey, value: "sk-openai-smoke")
    try check(try await api.credentials()["openai_api_key"]?.stringValue == "***", "openai credential not stored")
    try await api.setCredential(.openaiAPIKey, value: nil)
    try check(try await api.credentials()["openai_api_key"]?.stringValue == nil, "openai credential not cleared")
    print("smoke: settings credential set/clear ok")

    if let home = ProcessInfo.processInfo.environment["RUSHDINO_HOME"] {
        let path = URL(fileURLWithPath: home).appendingPathComponent("credentials.toml").path
        let mode = (try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? NSNumber)?.intValue
        try check(mode == 0o600, "credentials.toml mode is \(String(mode ?? 0, radix: 8)), expected 600")
        print("smoke: settings credentials.toml mode 600 ok")
    }

    try await api.deleteProfile(id: id)
    let remaining = try await api.getJSON("/api/profiles").arrayValue ?? []
    try check(!remaining.contains { $0["id"]?.stringValue == id }, "profile not deleted")
    try check(try await profileKey(id) == nil, "deleted profile key left behind")
    print("smoke: settings profile delete ok")
}

/// Opens the stopped turn's trace the way the trace panel does: from the
/// turn's `traceId`, through the recent-traces list, down to the span tree.
/// Writes the decoded tree to `$RUSHDINO_HOME/smoke-trace.json`.
private func traceRoundTrip(_ api: APIClient, conversationID: String) async throws {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "trace: \(message)") }
    }
    let deadline = Date().addingTimeInterval(10)
    var traceID: String?
    var detail: TraceDetail?
    while Date() < deadline {
        let turns = ChatTranscript.turns(try await api.getConversation(conversationID).messages)
        let last: String? = switch turns.last {
        case .agent(let turn)?: turn.traceId
        case .user(let message)?: ChatTranscript.unansweredTraces(turns)[message.id]
        case nil: nil
        }
        if let id = last {
            traceID = id
            let loaded = try? await api.getTrace(id)
            if let loaded, let root = loaded.root, root.span.status != .running {
                detail = loaded
                break
            }
        }
        try await Task.sleep(for: .milliseconds(200))
    }
    guard let traceID, let detail, let root = detail.root else {
        throw APIError(message: "trace: stopped turn has no closed trace (traceId \(traceID ?? "none"))")
    }
    try check(root.span.kind == .request, "root kind is \(root.span.kind.rawValue)")
    try check(root.children.contains { $0.span.kind == .llmCall }, "no llm_call under the request")
    try check(detail.spans.count == detail.spans.filter { $0.traceId == traceID }.count, "foreign spans in tree")

    let listed = try await api.getTraces(TraceQuery(conversationId: conversationID))
    try check(listed.items.contains { $0.traceId == traceID }, "trace missing from the conversation's list")

    let browser = await TraceBrowser(
        api: api,
        target: TraceTarget(traceID: traceID, scope: TraceQuery(conversationId: conversationID))
    )
    await browser.loadList()
    await browser.loadDetail()
    let (opened, selected, rows, recent) = await MainActor.run {
        (browser.detail?.traceId, browser.selectedSpanID, browser.rows.map(\.node.id), browser.recent.map(\.traceId))
    }
    try check(opened == traceID, "panel opened \(opened ?? "nothing")")
    try check(selected != nil, "panel selected no span")
    try check(rows.count == detail.spans.count, "panel shows \(rows.count) of \(detail.spans.count) spans")
    try check(recent.contains(traceID), "panel list is missing the trace")
    await MainActor.run { browser.window = .day }
    await browser.loadList()
    let dayRecent = await MainActor.run { browser.recent.map(\.traceId) }
    try check(dayRecent.contains(traceID), "24-hour window is missing the trace")
    await MainActor.run { browser.window = .any }
    await browser.loadList()
    try await renderTracePanel(browser)

    if let home = ProcessInfo.processInfo.environment["RUSHDINO_HOME"] {
        let raw = try await api.getJSON("/api/traces/\(APIClient.pathSegment(traceID))")
        let artifact: JSONValue = .object([
            "traceId": .string(traceID),
            "rootStatus": .string(root.span.status.rawValue),
            "spanKinds": .array(detail.spans.map { .string($0.kind.rawValue) }),
            "panelRows": .array(rows.map(JSONValue.string)),
            "trace": raw,
        ])
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let url = URL(fileURLWithPath: home).appendingPathComponent("smoke-trace.json")
        try encoder.encode(artifact).write(to: url)
        print("smoke: trace artifact \(url.path)")
    }
    print("smoke: trace panel opened \(traceID) (\(rows.count) spans, root \(root.span.status.rawValue))")
}

func firstConversationChange(_ api: APIClient) async throws {
    let (events, continuation) = AsyncStream<Void>.makeStream()
    let watcher = Task {
        defer { continuation.finish() }
        try await api.watchConversationChanges("desktop") { continuation.yield(()) }
    }
    defer { watcher.cancel(); continuation.finish() }
    try await withThrowingTaskGroup(of: Bool.self) { group in
        group.addTask {
            for await _ in events { return true }
            return false
        }
        group.addTask {
            try await Task.sleep(for: .seconds(10))
            return false
        }
        let first = try await group.next() ?? false
        group.cancelAll()
        guard first else { throw APIError(message: "no initial conversation changed notification") }
    }
}
