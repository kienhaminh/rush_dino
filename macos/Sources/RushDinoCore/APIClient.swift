import Foundation

public struct APIError: LocalizedError, Sendable {
    public let message: String
    public let statusCode: Int?
    /// Machine code from the body's `error`, e.g. `kill_switch_engaged`.
    public let code: String?
    public var errorDescription: String? { message }

    public init(message: String, statusCode: Int? = nil, code: String? = nil) {
        self.message = message
        self.statusCode = statusCode
        self.code = code
    }

    /// The part of `{"error": "<code>: <detail>"}` before the colon.
    static func code(from body: Data) -> String? {
        guard let error = JSONValue.parse(body)["error"]?.stringValue else { return nil }
        let code = error.split(separator: ":", maxSplits: 1).first.map(String.init) ?? error
        let trimmed = code.trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty || trimmed.contains(" ") ? nil : trimmed
    }
}

/// HTTP client for the RushDino server with HMAC-signed requests.
public final class APIClient: Sendable {
    public let baseURL: String
    private let secret: Data
    private let session: URLSession

    public init(baseURL: String, secretHex: String, session: URLSession = .shared) {
        self.baseURL = baseURL
        self.secret = Signer.decodeHex(secretHex)
        self.session = session
    }

    /// Signed `Authorization` header value for a bodyless GET (e.g. the WebSocket upgrade).
    public func authorization(method: String = "GET", path: String, body: Data = Data()) -> String {
        Signer.authorization(secret: secret, method: method, path: path, body: body)
    }

    public func getJSON(_ path: String) async throws -> JSONValue {
        JSONValue.parse(try await request("GET", path, body: nil))
    }

    @discardableResult
    public func postJSON(_ path: String, body: JSONValue?) async throws -> JSONValue {
        let data = try body.map { try JSONEncoder().encode($0) }
        return JSONValue.parse(try await request("POST", path, body: data))
    }

    /// Signed JSON request for mutations (`PATCH`, `PUT`, `DELETE`, ...).
    @discardableResult
    public func send(
        _ method: String, _ path: String, body: JSONValue? = nil, timeout: TimeInterval = 30
    ) async throws -> JSONValue {
        let data = try body.map { try JSONEncoder().encode($0) }
        return JSONValue.parse(try await request(method, path, body: data, timeout: timeout))
    }

    public func get<T: Decodable>(_ path: String, as type: T.Type = T.self) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await request("GET", path, body: nil))
    }

    public func getConversations() async throws -> ConversationListResponse {
        try await get("/api/conversations")
    }

    public func getConversation(
        _ conversationID: String,
        includePendingEpoch: Bool = false
    ) async throws -> ConversationDetail {
        let path = includePendingEpoch
            ? "/api/conversations/\(Self.pathSegment(conversationID))?pending=true"
            : "/api/conversations/\(Self.pathSegment(conversationID))"
        return try await get(path)
    }

    public func refreshConversationPrompt(_ conversationID: String) async throws -> RefreshConversationPromptResponse {
        let path = "/api/conversations/\(Self.pathSegment(conversationID))/refresh-prompt"
        let data = try await request("POST", path, body: Data("{}".utf8))
        return try JSONDecoder().decode(RefreshConversationPromptResponse.self, from: data)
    }

    public func getPanelState(conversationID: String, messageID: String, panelID: String) async throws -> PanelStateResponse {
        try await get(panelPath(conversationID: conversationID, messageID: messageID, panelID: panelID) + "/state")
    }

    public func savePanelState(
        conversationID: String,
        messageID: String,
        panelID: String,
        sourceHash: String,
        expectedVersion: Int,
        values: PanelState
    ) async throws -> PanelStateResponse {
        let body = try JSONEncoder().encode(PanelStateSaveRequest(
            sourceHash: sourceHash, expectedVersion: expectedVersion, values: values
        ))
        let data = try await request(
            "PUT", panelPath(conversationID: conversationID, messageID: messageID, panelID: panelID) + "/state",
            body: body
        )
        return try JSONDecoder().decode(PanelStateResponse.self, from: data)
    }

    public func performPanelAction(
        conversationID: String,
        messageID: String,
        panelID: String,
        sourceHash: String,
        actionID: String
    ) async throws -> PanelActionResponse {
        let body = try JSONEncoder().encode(PanelActionRequest(sourceHash: sourceHash, actionId: actionID))
        let data = try await request(
            "POST", panelPath(conversationID: conversationID, messageID: messageID, panelID: panelID) + "/actions",
            body: body
        )
        return try JSONDecoder().decode(PanelActionResponse.self, from: data)
    }

    private func panelPath(conversationID: String, messageID: String, panelID: String) -> String {
        "/api/conversations/\(Self.pathSegment(conversationID))/messages/\(Self.pathSegment(messageID))"
            + "/panels/\(Self.pathSegment(panelID))"
    }

    public func getWorkflows() async throws -> WorkflowListResponse {
        try await get("/api/workflows")
    }

    public func getWorkflow(_ workflowID: String) async throws -> WorkflowDetail {
        try await get("/api/workflows/\(Self.pathSegment(workflowID))")
    }

    public func getWorkflowTemplates(projectID: String) async throws -> WorkflowTemplateListResponse {
        try await get("/api/workflow-templates?projectId=\(Self.pathSegment(projectID))")
    }

    /// Sends one immutable template command in the context of a Project.
    @discardableResult
    public func sendWorkflowTemplateCommand(
        projectID: String,
        action: String,
        arguments: [String: JSONValue]
    ) async throws -> JSONValue {
        var body = arguments
        body["action"] = .string(action)
        body["commandId"] = .string(UUID().uuidString)
        body["projectId"] = .string(projectID)
        return try await postJSON("/api/workflow-templates/commands", body: .object(body))
    }

    public func sendWorkflowCommand(_ workflowID: String, command: WorkflowCommandRequest) async throws {
        let body = try JSONEncoder().encode(command)
        _ = try await request("POST", "/api/workflows/\(Self.pathSegment(workflowID))/commands", body: body)
    }

    public func getMetrics(range: MetricsRange, tzOffsetMinutes: Int) async throws -> MetricsResponse {
        try await get("/api/metrics?range=\(range.rawValue)&tzOffsetMinutes=\(tzOffsetMinutes)")
    }

    public func getTraces(_ query: TraceQuery) async throws -> TraceListResponse {
        try await get(query.path)
    }

    public func getTrace(_ traceID: String) async throws -> TraceDetail {
        try await get("/api/traces/\(Self.pathSegment(traceID))")
    }

    public func getTaskEvents(taskID: String, after cursor: Int, limit: Int = 100) async throws -> CommandEventPage {
        try await get("/api/commands/v1/tasks/\(Self.pathSegment(taskID))/events?cursor=\(cursor)&limit=\(limit)")
    }

    public func getTaskExecution(taskID: String, executionID: String, maxBytes: Int = 16384) async throws -> ExecutionInspection {
        try await get("/api/commands/v1/tasks/\(Self.pathSegment(taskID))/executions/\(Self.pathSegment(executionID))?maxBytes=\(maxBytes)")
    }

    public func getTaskArtifact(taskID: String, artifactID: String, maxBytes: Int = 65536) async throws -> ArtifactInspection {
        try await get("/api/commands/v1/tasks/\(Self.pathSegment(taskID))/artifacts/\(Self.pathSegment(artifactID))?maxBytes=\(maxBytes)")
    }

    public func getAgents() async throws -> AgentListResponse {
        try await get("/api/agents")
    }

    public func getAgentRuntime(_ agentID: String) async throws -> AgentRuntime {
        try await get("/api/agents/\(Self.pathSegment(agentID))/runtime")
    }

    public func persistAgent(_ request: PersistAgentRequest) async throws -> AgentSummary {
        let body = try JSONEncoder().encode(request)
        let data = try await self.request("POST", "/api/agents", body: body)
        return try JSONDecoder().decode(AgentSummary.self, from: data)
    }

    public func deleteAgent(_ agentID: String) async throws {
        _ = try await request("DELETE", "/api/agents/\(Self.pathSegment(agentID))", body: nil)
    }

    public func getRegisteredTools() async throws -> RegisteredToolsResponse {
        try await get("/api/system/tools")
    }

    public func getSkills() async throws -> AvailableSkillsResponse {
        try await get("/api/skills")
    }

    public func getProjects() async throws -> ProjectListResponse {
        try await get("/api/projects")
    }

    public func getProject(_ id: String) async throws -> ProjectDetail {
        try await get("/api/projects/\(Self.pathSegment(id))")
    }

    public func createProject(_ request: CreateProjectRequest) async throws -> ProjectSummary {
        let body = try JSONEncoder().encode(request)
        let data = try await self.request("POST", "/api/projects", body: body)
        return try JSONDecoder().decode(ProjectSummary.self, from: data)
    }

    public func updateProject(_ id: String, request: UpdateProjectRequest) async throws -> ProjectSummary {
        let body = try JSONEncoder().encode(request)
        let data = try await self.request("PATCH", "/api/projects/\(Self.pathSegment(id))", body: body)
        return try JSONDecoder().decode(ProjectSummary.self, from: data)
    }

    public func deleteProject(_ id: String) async throws {
        _ = try await request("DELETE", "/api/projects/\(Self.pathSegment(id))", body: nil)
    }

    public func linkProjectWorkflow(projectID: String, workflowID: String) async throws {
        let req = LinkWorkflowRequest(workflowId: workflowID)
        let body = try JSONEncoder().encode(req)
        _ = try await request("POST", "/api/projects/\(Self.pathSegment(projectID))/workflows", body: body)
    }

    public func unlinkProjectWorkflow(projectID: String, workflowID: String) async throws {
        _ = try await request(
            "DELETE",
            "/api/projects/\(Self.pathSegment(projectID))/workflows/\(Self.pathSegment(workflowID))",
            body: nil
        )
    }

    public func addProjectFolder(projectID: String, path: String, name: String? = nil) async throws -> ProjectFolder {
        let req = AddProjectFolderRequest(path: path, name: name)
        let body = try JSONEncoder().encode(req)
        let data = try await self.request("POST", "/api/projects/\(Self.pathSegment(projectID))/folders", body: body)
        return try JSONDecoder().decode(ProjectFolder.self, from: data)
    }

    public func deleteProjectFolder(projectID: String, folderID: String) async throws {
        _ = try await request(
            "DELETE",
            "/api/projects/\(Self.pathSegment(projectID))/folders/\(Self.pathSegment(folderID))",
            body: nil
        )
    }

    public func getBrainMemory() async throws -> BrainMemoryState {
        try await get("/api/system/soul-memory")
    }

    public func saveBrainMemory(_ file: BrainMemoryFile, content: String) async throws -> BrainMemoryFile {
        let body = try JSONEncoder().encode(BrainFileRequest(filename: file.name, content: content))
        let path: String
        let method: String
        if file.isDaily {
            let date = String(file.name.dropFirst("memory/daily/".count).dropLast(".md".count))
            path = "/api/system/soul-memory/daily/\(Self.pathSegment(date))"
            method = "PUT"
        } else {
            path = "/api/system/soul-memory/file"
            method = "PATCH"
        }
        let data = try await request(method, path, body: body)
        return try JSONDecoder().decode(BrainMemoryFile.self, from: data)
    }

    public func createTodayBrainNote() async throws -> BrainMemoryFile {
        let date = ServerDate.utcDay(Date())
        let path = "/api/system/soul-memory/daily/\(date)"
        let body = try JSONEncoder().encode(BrainFileRequest(filename: nil, content: ""))
        let data = try await request("PUT", path, body: body)
        return try JSONDecoder().decode(BrainMemoryFile.self, from: data)
    }

    public func getBrainFacts(query: String) async throws -> BrainFactsResponse {
        var components = URLComponents()
        components.queryItems = [URLQueryItem(name: "q", value: query), URLQueryItem(name: "limit", value: "100")]
        return try await get("/api/graph/facts?\(components.percentEncodedQuery ?? "")")
    }

    public func deleteBrainFact(_ id: String) async throws {
        _ = try await request("DELETE", "/api/graph/facts/\(Self.pathSegment(id))", body: nil)
    }

    public func setBrainGraphEnabled(_ enabled: Bool) async throws {
        _ = try await send("PATCH", "/api/config", body: .object([
            "knowledge_graph": .object(["enabled": .bool(enabled)])
        ]))
    }

    public func getKillSwitch() async throws -> KillSwitchState {
        try await get("/api/system/kill-switch")
    }

    public func setKillSwitch(engaged: Bool) async throws -> KillSwitchState {
        let body: JSONValue = .object(["engaged": .bool(engaged), "source": .string("desktop")])
        let data = try await request("POST", "/api/system/kill-switch", body: try JSONEncoder().encode(body))
        return try JSONDecoder().decode(KillSwitchState.self, from: data)
    }

    public func getCronJobs() async throws -> CronJobListResponse {
        try await get("/api/cron")
    }

    public func resumeCronJob(_ id: String) async throws -> CronJob {
        let data = try await request("POST", "/api/cron/\(Self.pathSegment(id))/resume", body: nil)
        return try JSONDecoder().decode(CronJob.self, from: data)
    }

    public func getCronRuns(_ id: String, limit: Int) async throws -> [CronRun] {
        let response: CronRunListResponse = try await get("/api/cron/\(Self.pathSegment(id))/runs?limit=\(limit)")
        return response.items
    }

    public func pauseCronJob(_ id: String) async throws -> CronJob {
        let data = try await request("POST", "/api/cron/\(Self.pathSegment(id))/pause", body: nil)
        return try JSONDecoder().decode(CronJob.self, from: data)
    }

    public func runCronJob(_ id: String) async throws -> CronRunStarted {
        let data = try await request("POST", "/api/cron/\(Self.pathSegment(id))/run", body: nil)
        return try JSONDecoder().decode(CronRunStarted.self, from: data)
    }

    public func deleteCronJob(_ id: String) async throws {
        _ = try await request("DELETE", "/api/cron/\(Self.pathSegment(id))", body: nil)
    }

    /// The agent's Lottie avatar file, or `nil` when it has none.
    public func getAgentAvatar(_ id: String) async throws -> Data? {
        do {
            return try await request("GET", "/api/agents/\(Self.pathSegment(id))/avatar.lottie.json", body: nil)
        } catch let error as APIError where error.statusCode == 404 {
            return nil
        }
    }

    /// Ids of the agents with work running now.
    public func getWorkingAgentIDs() async throws -> Set<String> {
        let progress = try await getJSON("/api/agents/progress?lookback_minutes=10&per_column=1")
        let lanes = progress["lanes"]?.arrayValue ?? []
        return Set(lanes.compactMap { lane in
            (lane["summary"]?["nowCount"]?.intValue ?? 0) > 0 ? lane["agentId"]?.stringValue : nil
        })
    }

    public func resumeAgent(_ id: String) async throws -> AgentSummary {
        let data = try await request("POST", "/api/agents/\(Self.pathSegment(id))/resume", body: nil)
        return try JSONDecoder().decode(AgentSummary.self, from: data)
    }

    public func getStudios() async throws -> StudioListResponse {
        try await get("/api/studios")
    }

    public func getStudio(_ id: String) async throws -> StudioDetail {
        try await get("/api/studios/\(Self.pathSegment(id))")
    }

    public func decideStudioRevision(_ id: String, revision: Int, decision: StudioDecision) async throws {
        _ = try await send(
            "POST", "/api/studios/\(Self.pathSegment(id))/revisions/\(revision)/decision",
            body: .object(["decision": .string(decision.rawValue)])
        )
    }

    public func activateStudioRevision(_ id: String, revision: Int) async throws {
        _ = try await send("POST", "/api/studios/\(Self.pathSegment(id))/revisions/\(revision)/activate", body: .object([:]))
    }

    public func deleteStudio(_ id: String) async throws {
        _ = try await request("DELETE", "/api/studios/\(Self.pathSegment(id))", body: nil)
    }

    /// One file of a ready revision with the policy the frame must apply.
    public func getStudioFile(_ address: StudioAddress) async throws -> StudioFile {
        let (data, response) = try await exchange("GET", address.apiPath, body: nil)
        return StudioFile(
            bytes: data,
            contentType: response.value(forHTTPHeaderField: "Content-Type") ?? "application/octet-stream",
            contentSecurityPolicy: response.value(forHTTPHeaderField: StudioFile.policyHeader)
        )
    }

    public static func pathSegment(_ value: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return value.addingPercentEncoding(withAllowedCharacters: allowed)
            ?? value
    }

    private func request(_ method: String, _ path: String, body: Data?, timeout: TimeInterval = 30) async throws -> Data {
        try await exchange(method, path, body: body, timeout: timeout).0
    }

    private func exchange(
        _ method: String, _ path: String, body: Data?, timeout: TimeInterval = 30
    ) async throws -> (Data, HTTPURLResponse) {
        guard let url = URL(string: baseURL + path) else {
            throw APIError(message: "Invalid URL \(baseURL)\(path)")
        }
        var request = URLRequest(url: url, timeoutInterval: timeout)
        request.httpMethod = method
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        // Sign over the path and the exact body bytes sent.
        request.setValue(
            authorization(method: method, path: path, body: body ?? Data()),
            forHTTPHeaderField: "Authorization"
        )
        let (data, response) = try await session.data(for: request)
        let http = response as? HTTPURLResponse
        let status = http?.statusCode ?? 0
        guard let http, (200..<300).contains(status) else {
            // Response bodies can contain provider, workspace, or user data;
            // only command errors and a refused workspace keep their message.
            let parsed = JSONValue.parse(data)
            if path.hasPrefix("/api/commands/v1/"), let message = parsed["error"]?["message"]?.stringValue {
                throw APIError(message: message, statusCode: status, code: parsed["error"]?["code"]?.stringValue)
            }
            let code = APIError.code(from: data)
            let message = code == WorkspaceRefusal.code
                ? parsed["error"]?.stringValue ?? "Server returned HTTP \(status)"
                : "Server returned HTTP \(status)"
            throw APIError(message: message, statusCode: status, code: code)
        }
        return (data, http)
    }
}

private struct PanelStateSaveRequest: Encodable {
    let sourceHash: String
    let expectedVersion: Int
    let values: PanelState
}

private struct PanelActionRequest: Encodable {
    let sourceHash: String
    let actionId: String
}
