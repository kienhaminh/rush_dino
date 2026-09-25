import Foundation

/// Events forwarded from the chat socket to the UI.
/// Every run shares the main conversation, so events carry the run id and the
/// store tells its own run apart from turns arriving from other channels.
public enum ChatSocketEvent: Sendable, Equatable {
    case runAccepted(runId: String)
    case chunk(delta: String, runId: String?)
    case completed(content: String?, runId: String?)
    case remoteUserMessage(channel: String?, content: String)
    case reset
    case tool(name: String, completed: Bool)
    case approval(PendingApproval)
    case approvalResolved(requestId: String)
    case inputRequest(InputRequest)
    case failure(String)
}

/// Chat WebSocket client for `/api/ws/chat`.
public final class ChatSocket: @unchecked Sendable {
    public static let path = "/api/ws/chat"

    private let task: URLSessionWebSocketTask
    public let events: AsyncStream<ChatSocketEvent>
    private let continuation: AsyncStream<ChatSocketEvent>.Continuation

    public init(api: APIClient, session: URLSession = .shared) throws {
        let wsBase = api.baseURL.replacingOccurrences(of: "http", with: "ws", options: .anchored)
        guard let url = URL(string: wsBase + Self.path) else {
            throw APIError(message: "Invalid WebSocket URL")
        }
        var request = URLRequest(url: url)
        request.setValue(api.authorization(path: Self.path), forHTTPHeaderField: "Authorization")
        task = session.webSocketTask(with: request)
        (events, continuation) = AsyncStream.makeStream(of: ChatSocketEvent.self)
    }

    public func connect() {
        task.resume()
        receiveNext()
    }

    public func close() {
        task.cancel(with: .normalClosure, reason: nil)
        continuation.finish()
    }

    /// Wait until the socket answers a ping, i.e. the upgrade succeeded.
    public func ping() async throws {
        try await withCheckedThrowingContinuation { (resume: CheckedContinuation<Void, Error>) in
            task.sendPing { error in
                if let error { resume.resume(throwing: error) } else { resume.resume() }
            }
        }
    }

    public func sendChat(_ message: String, thinkingMode: String = "medium") async throws {
        try await send([
            "message": .string(message),
            "profile_id": .null,
            "thinking_mode": .string(thinkingMode),
        ])
    }

    public func sendApproval(requestId: String, approved: Bool) async throws {
        try await send([
            "type": .string("approval_response"),
            "request_id": .string(requestId),
            "approved": .bool(approved),
        ])
    }

    private func send(_ payload: [String: JSONValue]) async throws {
        let data = try JSONEncoder().encode(JSONValue.object(payload))
        try await task.send(.string(String(decoding: data, as: UTF8.self)))
    }

    private func receiveNext() {
        task.receive { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(.string(let text)):
                if let event = Self.parse(Data(text.utf8)) { continuation.yield(event) }
                receiveNext()
            case .success(.data(let data)):
                if let event = Self.parse(data) { continuation.yield(event) }
                receiveNext()
            case .success:
                receiveNext()
            case .failure:
                continuation.yield(.failure("Chat connection closed"))
                continuation.finish()
            }
        }
    }

    /// Map one server frame to a typed event; unknown frame types are dropped.
    public static func parse(_ data: Data) -> ChatSocketEvent? {
        let payload = JSONValue.parse(data)
        guard let kind = payload["type"]?.stringValue else { return nil }
        let runId = payload["run_id"]?.stringValue
        let requestId = payload["request_id"]?.stringValue ?? ""
        let toolName = payload["tool_name"]?.stringValue ?? "Tool"

        switch kind {
        case "run_accepted":
            return runId.map(ChatSocketEvent.runAccepted)
        case "chat_chunk":
            return .chunk(delta: payload["delta"]?.stringValue ?? "", runId: runId)
        case "assistant_message":
            return .completed(content: payload["content"]?.stringValue, runId: runId)
        case "user_message":
            return .remoteUserMessage(
                channel: payload["channel"]?.stringValue,
                content: payload["content"]?.stringValue ?? ""
            )
        case "assistant_reset", "session_reset":
            return .reset
        case "tool_start":
            return .tool(name: toolName, completed: false)
        case "tool_end":
            return .tool(name: toolName, completed: true)
        case "approval_request":
            return .approval(PendingApproval(
                requestId: requestId,
                tool: payload["tool"]?.stringValue ?? "Tool",
                arguments: payload["args"] ?? .null
            ))
        case "approval_result":
            return .approvalResolved(requestId: requestId)
        case "input_request":
            return (try? JSONDecoder().decode(InputRequest.self, from: data)).map(ChatSocketEvent.inputRequest)
        case "error":
            return .failure(payload["message"]?.stringValue ?? "Unknown server error")
        default:
            return nil
        }
    }
}
