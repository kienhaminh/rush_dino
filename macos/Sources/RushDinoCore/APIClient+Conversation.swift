import Foundation

extension APIClient {
    public func conversationUpdates(_ id: String, cursor: String? = nil) async throws -> ConversationUpdates {
        let query = cursor.map { "?cursor=\(Self.pathSegment($0))" } ?? ""
        return try await get("/api/conversations/\(Self.pathSegment(id))/updates\(query)")
    }

    public func conversationHistory(_ id: String, before: String) async throws -> ConversationHistory {
        try await get("/api/conversations/\(Self.pathSegment(id))/messages?before=\(Self.pathSegment(before))")
    }

    /// Mutations are never retried on reconnect, including uncertain admission outcomes.
    public func submitChat(_ message: String, conversationID: String, steering: ChatSteering? = nil) async throws -> ConversationRun {
        let path: String
        let body: JSONValue
        if let steering {
            path = "/api/runs/\(Self.pathSegment(steering.runID))/steer"
            body = .object(["message": .string(message), "requestId": .string(steering.requestID)])
        } else {
            path = "/api/runs"
            body = .object(["message": .string(message), "conversationId": .string(conversationID), "skillNames": .array([])])
        }
        let response = try await postJSON(path, body: body)
        return try JSONDecoder().decode(ConversationRun.self, from: JSONEncoder().encode(response))
    }

    public func answerChatInput(_ id: String, values: [String: JSONValue]?, displayedCommand: String? = nil) async throws {
        var body: [String: JSONValue] = ["status": .string(values == nil ? "cancelled" : "submitted")]
        if let values { body["values"] = .object(values) }
        if values != nil, let displayedCommand { body["displayedCommand"] = .string(displayedCommand) }
        try await postJSON("/api/input-requests/\(Self.pathSegment(id))", body: .object(body))
    }

    /// A single authenticated connection. Its owner reconnects with fresh auth,
    /// never Last-Event-ID: only /updates cursors carry recovery state.
    public func watchConversationChanges(
        _ id: String,
        connected: @escaping @Sendable () async -> Void = {},
        changed: @escaping @Sendable () async -> Void
    ) async throws {
        let path = "/api/conversations/\(Self.pathSegment(id))/events"
        var request = URLRequest(url: URL(string: baseURL + path)!, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 90)
        request.setValue(authorization(path: path), forHTTPHeaderField: "Authorization")
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        let (bytes, response) = try await session.bytes(for: request)
        defer { bytes.task.cancel() }
        guard let response = response as? HTTPURLResponse,
              response.statusCode == 200,
              response.value(forHTTPHeaderField: "Content-Type")?.split(separator: ";").first?.trimmingCharacters(in: .whitespaces) == "text/event-stream" else {
            throw APIError(message: "Conversation notifications unavailable", statusCode: (response as? HTTPURLResponse)?.statusCode)
        }
        await connected()
        try await withTaskCancellationHandler {
            var line = [UInt8]()
            var event = ""
            var hasData = false
            var carriageReturn = false
            for try await byte in bytes {
                try Task.checkCancellation()
                if byte == 10, carriageReturn { carriageReturn = false; continue }
                carriageReturn = byte == 13
                if byte != 10, byte != 13 {
                    line.append(byte)
                    guard line.count <= 4096 else { throw APIError(message: "Conversation notification exceeds its limit") }
                    continue
                }
                let text = String(decoding: line, as: UTF8.self)
                line.removeAll(keepingCapacity: true)
                if text.isEmpty {
                    if event == "changed", hasData { await changed() }
                    event = ""
                    hasData = false
                } else if text.hasPrefix("event:") {
                    let value = String(text.dropFirst(6))
                    event = value.hasPrefix(" ") ? String(value.dropFirst()) : value
                } else if text.hasPrefix("data:") || text == "data" {
                    hasData = true
                }
            }
        } onCancel: {
            bytes.task.cancel()
        }
    }
}
