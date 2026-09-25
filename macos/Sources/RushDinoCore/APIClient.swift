import Foundation

public struct APIError: LocalizedError, Sendable {
    public let message: String
    public let statusCode: Int?
    public var errorDescription: String? { message }

    public init(message: String, statusCode: Int? = nil) {
        self.message = message
        self.statusCode = statusCode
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
    public func send(_ method: String, _ path: String, body: JSONValue? = nil) async throws -> JSONValue {
        let data = try body.map { try JSONEncoder().encode($0) }
        return JSONValue.parse(try await request(method, path, body: data))
    }

    public func get<T: Decodable>(_ path: String, as type: T.Type = T.self) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await request("GET", path, body: nil))
    }

    public func getConversations() async throws -> ConversationListResponse {
        try await get("/api/conversations")
    }

    public func getConversation(_ conversationID: String) async throws -> ConversationDetail {
        try await get("/api/conversations/\(Self.pathSegment(conversationID))")
    }

    public func getWorkflows() async throws -> WorkflowListResponse {
        try await get("/api/workflows")
    }

    public func getWorkflow(_ workID: String) async throws -> WorkflowDetail {
        try await get("/api/workflows/\(Self.pathSegment(workID))")
    }

    public func sendWorkflowCommand(_ workID: String, command: WorkflowCommandRequest) async throws {
        let body = try JSONEncoder().encode(command)
        _ = try await request("POST", "/api/workflows/\(Self.pathSegment(workID))/commands", body: body)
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

    public static func pathSegment(_ value: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return value.addingPercentEncoding(withAllowedCharacters: allowed)
            ?? value
    }

    private func request(_ method: String, _ path: String, body: Data?) async throws -> Data {
        guard let url = URL(string: baseURL + path) else {
            throw APIError(message: "Invalid URL \(baseURL)\(path)")
        }
        var request = URLRequest(url: url, timeoutInterval: 30)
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
            // Response bodies can contain provider, workspace, or user data.
            throw APIError(message: "Server returned HTTP \(status)", statusCode: status)
        }
        return data
    }
}
