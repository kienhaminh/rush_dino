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


    public func getMetrics(range: MetricsRange, tzOffsetMinutes: Int) async throws -> MetricsResponse {
        try await get("/api/metrics?range=\(range.rawValue)&tzOffsetMinutes=\(tzOffsetMinutes)")
    }

    public func getTraces(_ query: TraceQuery) async throws -> TraceListResponse {
        try await get(query.path)
    }

    public func getTrace(_ traceID: String) async throws -> TraceDetail {
        try await get("/api/traces/\(Self.pathSegment(traceID))")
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

    public func getKillSwitch() async throws -> KillSwitchState {
        try await get("/api/system/kill-switch")
    }

    public func setKillSwitch(engaged: Bool) async throws -> KillSwitchState {
        let body: JSONValue = .object(["engaged": .bool(engaged), "source": .string("desktop")])
        let data = try await request("POST", "/api/system/kill-switch", body: try JSONEncoder().encode(body))
        return try JSONDecoder().decode(KillSwitchState.self, from: data)
    }

    public func resumeAgent(_ id: String) async throws -> AgentSummary {
        let data = try await request("POST", "/api/agents/\(Self.pathSegment(id))/resume", body: nil)
        return try JSONDecoder().decode(AgentSummary.self, from: data)
    }

    public static func pathSegment(_ value: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return value.addingPercentEncoding(withAllowedCharacters: allowed)
            ?? value
    }

    private func request(_ method: String, _ path: String, body: Data?, timeout: TimeInterval = 30) async throws -> Data {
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
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            // Response bodies can contain provider, workspace, or user data;
            // only command errors keep their message.
            let parsed = JSONValue.parse(data)
            if path.hasPrefix("/api/commands/v1/"), let message = parsed["error"]?["message"]?.stringValue {
                throw APIError(message: message, statusCode: status, code: parsed["error"]?["code"]?.stringValue)
            }
            throw APIError(message: "Server returned HTTP \(status)", statusCode: status, code: APIError.code(from: data))
        }
        return data
    }
}
