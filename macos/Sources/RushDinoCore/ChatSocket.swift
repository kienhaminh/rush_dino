import Foundation

/// Events forwarded from a conversation-bound chat socket to the UI.
public enum ChatSocketEvent: Sendable, Equatable {
    case runAccepted(runId: String)
    case chunk(delta: String, runId: String?)
    case completed(message: ChatMessage?, runId: String?)
    /// The live assistant reply restarted; drop the partial text.
    case reset
    case tool(ToolStep, runId: String?)
    /// A command task has persisted events after `cursor`; fetch them.
    case commandEvent(taskId: String, cursor: Int)
    case inputRequest(InputRequest)
    /// Metadata-only notice that another conversation changed. It never
    /// carries transcript content.
    case conversationActivity(conversationID: String, source: String, activity: String)
    case failure(String)
}

/// Chat WebSocket client for `/api/ws/chat`.
public final class ChatSocket: @unchecked Sendable {
    public static let path = "/api/ws/chat"

    private let task: URLSessionWebSocketTask
    private let conversationID: String?
    public let events: AsyncStream<ChatSocketEvent>
    private let continuation: AsyncStream<ChatSocketEvent>.Continuation

    public init(api: APIClient, conversationID: String? = nil, session: URLSession = .shared) throws {
        let wsBase = api.baseURL.replacingOccurrences(of: "http", with: "ws", options: .anchored)
        guard let url = URL(string: wsBase + Self.path) else {
            throw APIError(message: "Invalid WebSocket URL")
        }
        var request = URLRequest(url: url)
        request.setValue(api.authorization(path: Self.path), forHTTPHeaderField: "Authorization")
        task = session.webSocketTask(with: request)
        self.conversationID = conversationID
        (events, continuation) = AsyncStream.makeStream(of: ChatSocketEvent.self)
    }

    public func connect(conversationID: String) async throws {
        task.resume()
        try await send([
            "type": .string("select_conversation"),
            "conversation_id": .string(conversationID),
        ])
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

    public func sendChat(
        _ message: String,
        thinkingMode: String = "medium",
        projectID: String? = nil,
        profileID: String? = nil,
        model: String? = nil
    ) async throws {
        try await send(Self.chatFrame(
            message,
            thinkingMode: thinkingMode,
            projectID: projectID,
            profileID: profileID,
            model: model
        ))
    }

    /// Project context runs this Main chat request with scoped Project context.
    static func chatFrame(
        _ message: String,
        thinkingMode: String,
        projectID: String?,
        profileID: String? = nil,
        model: String? = nil
    ) -> [String: JSONValue] {
        var frame: [String: JSONValue] = [
            "message": .string(message),
            "thinking_mode": .string(thinkingMode),
        ]
        if let projectID {
            frame["project_id"] = .string(projectID)
        }
        if let profileID {
            frame["profile_id"] = .string(profileID)
        }
        if let model {
            frame["model"] = .string(model)
        }
        return frame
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
                if let event = Self.parse(Data(text.utf8), expectedConversationID: conversationID) { continuation.yield(event) }
                receiveNext()
            case .success(.data(let data)):
                if let event = Self.parse(data, expectedConversationID: conversationID) { continuation.yield(event) }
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
    public static func parse(_ data: Data, expectedConversationID: String? = nil) -> ChatSocketEvent? {
        let payload = JSONValue.parse(data)
        guard let kind = payload["type"]?.stringValue else { return nil }
        let frameConversationID = payload["conversation_id"]?.stringValue
        if let expectedConversationID,
           let frameConversationID,
           frameConversationID != expectedConversationID,
           kind != "conversation_activity", kind != "command_event" {
            return nil
        }
        let runId = payload["run_id"]?.stringValue
        let toolName = payload["tool_name"]?.stringValue ?? "Tool"

        switch kind {
        case "conversation_activity":
            guard let id = frameConversationID,
                  let source = payload["source"]?.stringValue,
                  let activity = payload["activity"]?.stringValue else { return nil }
            return .conversationActivity(conversationID: id, source: source, activity: activity)
        case "run_accepted":
            return runId.map(ChatSocketEvent.runAccepted)
        case "chat_chunk":
            return .chunk(delta: payload["delta"]?.stringValue ?? "", runId: runId)
        case "assistant_message":
            var frame = payload.objectValue ?? [:]
            frame["role"] = .string(ChatRole.assistant.rawValue)
            if let messageID = payload["message_id"] { frame["id"] = messageID }
            let data = try? JSONEncoder().encode(JSONValue.object(frame))
            var message = data.flatMap { try? JSONDecoder().decode(ChatMessage.self, from: $0) }
            if payload["message_id"] == nil { message?.id = "" }
            return .completed(message: message, runId: runId)
        case "assistant_reset":
            return .reset
        case "tool_start":
            let step = ToolStep(
                id: payload["tool_call_id"]?.stringValue ?? "",
                name: toolName,
                arguments: payload["args"],
                state: .running
            )
            return .tool(step, runId: runId)
        case "tool_end":
            let result = payload["result"].map { $0.stringValue ?? $0.pretty }
            let failed = payload["is_error"]?.boolValue ?? false
            let step = ToolStep(
                id: payload["tool_call_id"]?.stringValue ?? "",
                name: toolName,
                result: result,
                state: failed ? .failed : .done
            )
            return .tool(step, runId: runId)
        case "command_event":
            guard let taskId = payload["task_id"]?.stringValue,
                  let cursor = payload["cursor"]?.intValue else { return nil }
            return .commandEvent(taskId: taskId, cursor: cursor)
        case "input_request":
            return (try? JSONDecoder().decode(InputRequest.self, from: data)).map(ChatSocketEvent.inputRequest)
        case "error":
            return .failure(payload["message"]?.stringValue ?? "Unknown server error")
        default:
            return nil
        }
    }
}
