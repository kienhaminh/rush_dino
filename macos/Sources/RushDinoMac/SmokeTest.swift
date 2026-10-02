import AppKit
import Foundation
import RushDinoCore

/// Headless `--smoke` check: boot the server, make a signed request, open
/// the chat socket, and exit 0 on success. Used by `scripts/build-and-run.sh smoke`.
enum SmokeTest {
    static func runAndExit() -> Never {
        let environment = ProcessInfo.processInfo.environment
        if environment["RUSHDINO_HERD_ARTIFACT_DIR"] == nil && environment["RUSHDINO_PAGES_ARTIFACT_DIR"] == nil
            && environment["RUSHDINO_PROMPT_CACHE_ARTIFACT"] == nil && environment["RUSHDINO_CHAT_ARTIFACT_DIR"] == nil
            && environment["RUSHDINO_SETTINGS_ARTIFACT_DIR"] == nil
            && environment["RUSHDINO_METRICS_CHARTS_ARTIFACT_DIR"] == nil {
            Task.detached { exit(await run()) }
            dispatchMain()
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        Task.detached { exit(await run()) }
        app.run()
        fatalError("Smoke application stopped before completion")
    }

    private static func run() async -> Int32 {
        var backend: BackendProcess?
        defer { backend?.stop() }
        do {
            if let directory = ProcessInfo.processInfo.environment["RUSHDINO_METRICS_CHARTS_ARTIFACT_DIR"] {
                try await metricsChartsReview(directory)
                return 0
            }
            if let directory = ProcessInfo.processInfo.environment["RUSHDINO_SETTINGS_ARTIFACT_DIR"] {
                try await settingsReview(directory)
                return 0
            }
            if ProcessInfo.processInfo.environment["RUSHDINO_CHAT_FLOW_ONLY"] == "1" {
                try await launchRoundTrip()
                return 0
            }
            if let directory = ProcessInfo.processInfo.environment["RUSHDINO_CHAT_ARTIFACT_DIR"] {
                try await renderChatFidelity(directory)
                return 0
            }
            if ProcessInfo.processInfo.environment["RUSHDINO_PROMPT_CACHE_ARTIFACT"] != nil {
                try await renderPromptCacheArtifact()
                return 0
            }
            try await renderPages()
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
            let socket = try ChatSocket(api: api, conversationID: "desktop")
            try await socket.connect(conversationID: ConversationSelection.desktopDefaultID)
            try await socket.ping()
            print("smoke: chat socket ok")
            // Send a real chat frame; any server-authored reply (an `error`
            // frame without a provider) proves the payload shape is accepted.
            try await socket.sendChat("ping")
            let reply = try await firstEvent(socket.events, timeout: .seconds(10))
            socket.close()
            if case .failure(let message) = reply, message == "Chat connection closed" {
                throw APIError(message: "socket closed after chat send")
            }
            print("smoke: chat send answered with \(reply)")
            try await chatControlsRoundTrip(api)
            try await settingsRoundTrip(api)
            try await telegramRoundTrip(api)
            try await channelMetricsRoundTrip(api)
            try await autonomyRoundTrip(api)
            try await herdRoundTrip(api)
            try await tokenAnalyticsRoundTrip(api)
            try await experimentsRoundTrip(api)
            try await machineRoundTrip(api)
            try await launchRoundTrip()
            return 0
        } catch {
            print("smoke: FAILED: \(error.localizedDescription)")
            return 1
        }
    }
}

/// Drives the chat screen's Stop and New Chat calls against a real run: a
/// keyless Ollama profile pointed at a closed port gets a run accepted, the
/// run is aborted (twice, a finished run must still accept it) and waited to
/// a terminal state, then the desktop conversation resets to empty history.
private func chatControlsRoundTrip(_ api: APIClient) async throws {
    let desktop = ConversationSelection.desktopDefaultID
    let profile = try await api.createProfile(ProfileDraft(
        name: "Smoke chat", providerKind: .ollama, defaultModel: "smoke", baseURL: "http://127.0.0.1:9"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "chat: profile has no id") }
    try await api.setDefaultProfile(id: profileID)

    let socket = try ChatSocket(api: api, conversationID: desktop)
    try await socket.connect(conversationID: desktop)
    defer { socket.close() }
    try await socket.sendChat("stop me")
    let accepted = try await firstEvent(socket.events, timeout: .seconds(10)) {
        if case .runAccepted = $0 { return true }
        if case .failure = $0 { return true }
        return false
    }
    guard case .runAccepted(let runID) = accepted else {
        throw APIError(message: "chat: expected run_accepted, got \(accepted)")
    }
    let runPath = "/api/runs/\(APIClient.pathSegment(runID))"
    for _ in 0..<2 {
        let run = try await api.send("POST", "\(runPath)/abort")
        guard run["id"]?.stringValue == runID else { throw APIError(message: "chat: abort returned \(run)") }
    }
    let finished = try await api.getJSON("\(runPath)/wait?timeout_ms=10000&require_terminal=true")
    let state = finished["state"]?.stringValue ?? "?"
    guard ["aborted", "failed", "completed"].contains(state) else {
        throw APIError(message: "chat: run not terminal after abort (\(state))")
    }
    let runs: ChatRunList = try await api.get("/api/sessions/\(APIClient.pathSegment(desktop))/runs?limit=100")
    guard let saved = runs.items.first(where: { $0.id == runID }), saved.isTerminal,
          saved.state == state, saved.traceId != nil else {
        throw APIError(message: "chat: terminal run is missing its durable trace association")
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

    // The Decisions panel reads the server-wide approval queue.
    let pending = try await api.getJSON("/api/approvals")["pending"] ?? .null
    let queue = try JSONDecoder().decode([ApprovalQueueItem].self, from: JSONEncoder().encode(pending))
    print("smoke: decisions queue ok (\(queue.count) pending)")

    for range in MetricsRange.allCases {
        let report = try await api.getMetrics(range: range, tzOffsetMinutes: TimeZone.current.secondsFromGMT() / 60)
        guard !report.timeline.isEmpty else {
            throw APIError(message: "metrics: \(range.rawValue) report is empty")
        }
    }
    print("smoke: metrics report ok")
    try await projectPmRoundTrip(api)
    try await commandApprovalRoundTrip(api)
    try await api.deleteProfile(id: profileID)
}

@MainActor
private func projectPmRoundTrip(_ api: APIClient) async throws {
    let alpha = try await api.createProject(CreateProjectRequest(name: "Smoke Alpha"))
    let beta = try await api.createProject(CreateProjectRequest(name: "Smoke Beta"))
    guard let pm = alpha.pmAgentId, pm != beta.pmAgentId else {
        throw APIError(message: "project PM: missing independent assignment")
    }
    let ensured = try await api.ensureProjectPM(projectID: alpha.id)
    guard ensured.agentId == pm else { throw APIError(message: "project PM: duplicate assignment") }
    let main = AppStore.defaultDesktopConversationID
    let socket = try ChatSocket(api: api, conversationID: main)
    try await socket.connect(conversationID: main)
    defer { socket.close() }
    try await socket.sendChat("unknown Project", projectID: "proj_missing")
    let refused = try await firstEvent(socket.events, timeout: .seconds(10)) {
        if case .runAccepted = $0 { return true }
        if case .failure = $0 { return true }
        return false
    }
    guard case .failure = refused else { throw APIError(message: "project PM: unknown Project accepted") }
    try await socket.sendChat("right project", projectID: alpha.id)
    let accepted = try await firstEvent(socket.events, timeout: .seconds(10)) {
        if case .runAccepted = $0 { return true }
        if case .failure = $0 { return true }
        return false
    }
    guard case .runAccepted(let runID) = accepted else { throw APIError(message: "project PM: expected run_accepted") }
    let runPath = "/api/runs/\(APIClient.pathSegment(runID))"
    let controls = AppStore()
    controls.api = api
    controls.selection = .project(alpha.id)
    await controls.stopProjectRun(runID, projectID: alpha.id)
    guard controls.projectError == nil else { throw APIError(message: controls.projectError!) }
    _ = try await api.getJSON("\(runPath)/wait?timeout_ms=10000&require_terminal=true")
    let detail = try await api.getProject(alpha.id)
    guard detail.conversations.isEmpty, detail.activity.map(\.id) == [runID],
          detail.activity.allSatisfy({ $0.conversationId == main }), detail.plans.isEmpty else {
        throw APIError(message: "project PM: incorrect Activity or extra user chat")
    }
    try await api.deleteProject(alpha.id)
    try await api.deleteProject(beta.id)
    print("smoke: Project PM assignment and Main routing ok")
}

/// Decisions: a task write that needs approval is listed with its
/// workspace and expiry, and the card's resolve envelope releases it once.
private func commandApprovalRoundTrip(_ api: APIClient) async throws {
    let folder = FileManager.default.temporaryDirectory
        .appendingPathComponent("rushdino-smoke-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let project = try await api.createProject(CreateProjectRequest(name: "Smoke Approvals", path: folder.path))
    let conversationID = ConversationSelection.desktopDefaultID
    guard let workspace = try await api.getProject(project.id).folders.first?.id else {
        throw APIError(message: "approvals: project has no folder")
    }
    let admitted = try await api.send("POST", "/api/commands/v1/tasks", body: .object([
        "protocolVersion": .number(1), "commandId": .string("exec.task"), "contractVersion": .number(1),
        "requestId": .string(UUID().uuidString),
        "arguments": .object([
            "projectId": .string(project.id), "conversationId": .string(conversationID),
            "objective": .string("smoke approval"), "mode": .string("reasoning"),
            "grant": .object(["approvalRequired": .array([.string("files.write")])]),
        ]),
    ]))
    guard let token = admitted["data"]?["credential"]?["token"]?.stringValue,
          let taskID = admitted["data"]?["taskId"]?.stringValue else {
        throw APIError(message: "approvals: admission returned no credential")
    }
    let socket = try ChatSocket(api: api, conversationID: conversationID)
    try await socket.connect(conversationID: conversationID)
    defer { socket.close() }
    var request = URLRequest(url: URL(string: api.baseURL + "/api/commands/v1/invoke")!)
    request.httpMethod = "POST"
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    request.setValue(token, forHTTPHeaderField: "x-rushdino-task-token")
    request.httpBody = try JSONEncoder().encode(JSONValue.object([
        "protocolVersion": .number(1), "commandId": .string("files.write"), "contractVersion": .number(1),
        "requestId": .string(UUID().uuidString),
        "arguments": .object([
            "workspaceId": .string(workspace), "path": .string("smoke.txt"),
            "content": .string("approved"), "createOnly": .bool(true),
        ]),
    ]))
    let waiting = JSONValue.parse(try await URLSession.shared.data(for: request).0)
    guard waiting["status"]?.stringValue == "awaiting_approval",
          let approvalID = waiting["data"]?["approvalId"]?.stringValue else {
        throw APIError(message: "approvals: write did not wait for approval: \(waiting)")
    }
    let commands = try await api.getJSON("/api/approvals")["commands"] ?? .null
    let queue = try JSONDecoder().decode([CommandApproval].self, from: JSONEncoder().encode(commands))
    guard let approval = queue.first(where: { $0.id == approvalID }),
          approval.resourceLines.contains(where: { $0.hasSuffix(folder.lastPathComponent) }),
          approval.expiresAt != nil else {
        throw APIError(message: "approvals: queue lacks \(approvalID) with its workspace and expiry")
    }
    let resolved = try await api.send(
        "POST", "/api/commands/v1/invoke",
        body: approval.resolveEnvelope(requestID: UUID().uuidString, approved: true)
    )
    let written = try? String(contentsOf: folder.appendingPathComponent("smoke.txt"), encoding: .utf8)
    guard resolved["data"]?["state"]?.stringValue == "released", written == "approved" else {
        throw APIError(message: "approvals: release failed: \(resolved)")
    }
    try await taskActivityRoundTrip(api, socket: socket, taskID: taskID, projectID: project.id)
    try await api.deleteProject(project.id)
    print("smoke: command approval ok (\(approvalID) released once)")
}

/// Activity: the task's persisted events load into the inspector from
/// cursor 0, a socket notice names the task, a second read after the
/// cursor adds nothing, and the project's Activity row links the task.
@MainActor
private func taskActivityRoundTrip(_ api: APIClient, socket: ChatSocket, taskID: String, projectID: String) async throws {
    let notice = try await firstEvent(socket.events, timeout: .seconds(10)) {
        if case .commandEvent(let task, _) = $0 { return task == taskID }
        return false
    }
    guard case .commandEvent(_, let cursor) = notice else {
        throw APIError(message: "activity: no command_event notice for \(taskID)")
    }
    let inspector = TaskActivityInspector(api: api, target: TaskActivityTarget(taskID: taskID))
    await inspector.refresh()
    let timeline = inspector.timeline
    let kinds = Set(timeline.events.map(\.kind))
    guard inspector.error == nil, timeline.cursor >= cursor,
          kinds.isSuperset(of: [.approvalState, .commandStarted, .commandResult]) else {
        throw APIError(message: "activity: timeline \(timeline.events.map(\.kind)) error \(inspector.error ?? "-")")
    }
    let again = try await api.getTaskEvents(taskID: taskID, after: timeline.cursor)
    guard again.events.isEmpty, again.nextCursor == timeline.cursor else {
        throw APIError(message: "activity: a read after cursor \(timeline.cursor) returned \(again.events.count) events")
    }
    let row = try await api.getProject(projectID).activity.first { $0.taskId == taskID }
    guard row?.executions != nil else {
        throw APIError(message: "activity: the project's Activity does not link \(taskID)")
    }
    print("smoke: task activity ok (\(timeline.events.count) events to cursor \(timeline.cursor))")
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

    let created = try await api.createProfile(ProfileDraft(
        name: "Smoke", providerKind: .anthropic, defaultModel: "claude-sonnet-5", apiKey: "sk-smoke"
    ))
    guard let id = created["id"]?.stringValue else { throw APIError(message: "settings: create returned no id") }
    try check(try await profileKey(id) == "***", "created profile key not stored")

    try await api.setDefaultProfile(id: id)
    try check(try await api.getJSON("/api/config")["default_profile_id"]?.stringValue == id, "default not set")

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

private func firstEvent(
    _ events: AsyncStream<ChatSocketEvent>,
    timeout: Duration,
    where matches: @escaping @Sendable (ChatSocketEvent) -> Bool = { _ in true }
) async throws -> ChatSocketEvent {
    try await withThrowingTaskGroup(of: ChatSocketEvent?.self) { group in
        group.addTask {
            for await event in events where matches(event) { return event }
            return nil
        }
        group.addTask {
            try await Task.sleep(for: timeout)
            return nil
        }
        let first = try await group.next() ?? nil
        group.cancelAll()
        guard let first else { throw APIError(message: "no reply to chat send") }
        return first
    }
}
