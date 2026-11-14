import Foundation
import Network
import os
import RushDinoCore

/// A loopback OpenAI fixture. Responses requests and replies are adapted to
/// the single-chunk Chat Completions fixtures used by the smoke scenarios.
final class SmokeMockProvider: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "smoke.mock-provider")
    private let lock = NSLock()
    private let reply: @Sendable (JSONValue) -> String
    private var served = 0

    var requests: Int { lock.withLock { served } }

    init(reply: @escaping @Sendable (JSONValue) -> String) throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        self.reply = reply
    }

    /// One streamed chunk `delta` followed by fixed usage.
    static func events(delta: String, prompt: Int, completion: Int, cached: Int = 0) -> String {
        let usage = #"{"choices":[],"usage":{"prompt_tokens":\#(prompt),"completion_tokens":\#(completion),"total_tokens":\#(prompt + completion),"prompt_tokens_details":{"cached_tokens":\#(cached)}}}"#
        return "data: \(delta)\n\ndata: \(usage)\n\ndata: [DONE]\n\n"
    }

    func start() async throws -> UInt16 {
        listener.newConnectionHandler = { [weak self] connection in self?.accept(connection) }
        return try await withCheckedThrowingContinuation { continuation in
            let done = OSAllocatedUnfairLock(initialState: false)
            listener.stateUpdateHandler = { [listener] state in
                let result: Result<UInt16, Error>? = switch state {
                case .ready: .success(listener.port?.rawValue ?? 0)
                case .failed(let error): .failure(error)
                default: nil
                }
                guard let result else { return }
                let first = done.withLock { resumed -> Bool in
                    defer { resumed = true }
                    return !resumed
                }
                if first { continuation.resume(with: result) }
            }
            listener.start(queue: queue)
        }
    }

    func stop() {
        listener.cancel()
    }

    private func accept(_ connection: NWConnection) {
        connection.start(queue: queue)
        receive(connection, buffer: Data())
    }

    private func receive(_ connection: NWConnection, buffer: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 1 << 20) { [weak self] data, _, complete, error in
            guard let self else { return }
            var buffer = buffer
            if let data { buffer.append(data) }
            if let body = Self.body(of: buffer) {
                self.respond(connection, to: body)
            } else if complete || error != nil {
                connection.cancel()
            } else {
                self.receive(connection, buffer: buffer)
            }
        }
    }

    /// The request body once headers and `Content-Length` bytes have arrived.
    private static func body(of buffer: Data) -> Data? {
        guard let end = buffer.range(of: Data("\r\n\r\n".utf8)) else { return nil }
        let headers = String(decoding: buffer[..<end.lowerBound], as: UTF8.self)
        let length = headers.split(separator: "\r\n").compactMap { line -> Int? in
            let parts = line.split(separator: ":", maxSplits: 1)
            guard parts.count == 2, parts[0].lowercased() == "content-length" else { return nil }
            return Int(parts[1].trimmingCharacters(in: .whitespaces))
        }.first ?? 0
        let body = buffer[end.upperBound...]
        return body.count >= length ? Data(body.prefix(length)) : nil
    }

    private func respond(_ connection: NWConnection, to body: Data) {
        lock.withLock { served += 1 }
        let request = JSONValue.parse(body)
        let responses = request["input"]?.arrayValue != nil
        let stream = reply(responses ? Self.chatRequest(request) : request)
        let events = Data((responses ? Self.responsesStream(stream) : stream).utf8)
        var response = Data(("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"
            + "Content-Length: \(events.count)\r\nConnection: close\r\n\r\n").utf8)
        response.append(events)
        connection.send(content: response, completion: .contentProcessed { _ in connection.cancel() })
    }

    private static func chatRequest(_ request: JSONValue) -> JSONValue {
        var object = request.objectValue ?? [:]
        var messages: [JSONValue] = []
        if let instructions = request["instructions"]?.stringValue {
            messages.append(.object(["role": .string("system"), "content": .string(instructions)]))
        }
        for item in request["input"]?.arrayValue ?? [] {
            switch item["type"]?.stringValue {
            case "function_call_output":
                messages.append(.object([
                    "role": .string("tool"), "tool_call_id": item["call_id"] ?? .null,
                    "content": item["output"] ?? .null,
                ]))
            case "function_call":
                messages.append(.object([
                    "role": .string("assistant"), "content": .null,
                    "tool_calls": .array([.object([
                        "id": item["call_id"] ?? .null, "type": .string("function"),
                        "function": .object(["name": item["name"] ?? .null, "arguments": item["arguments"] ?? .null]),
                    ])]),
                ]))
            default:
                let text = item["content"]?.stringValue
                    ?? (item["content"]?.arrayValue ?? []).compactMap { $0["text"]?.stringValue }.joined()
                messages.append(.object(["role": item["role"] ?? .null, "content": .string(text)]))
            }
        }
        object["messages"] = .array(messages)
        object["tools"] = .array((request["tools"]?.arrayValue ?? []).map {
            .object(["type": .string("function"), "function": $0])
        })
        return .object(object)
    }

    private static func responsesStream(_ stream: String) -> String {
        var events: [JSONValue] = []
        var usage: JSONValue = .null
        for line in stream.components(separatedBy: "\n") where line.hasPrefix("data: ") && line != "data: [DONE]" {
            let chunk = JSONValue.parse(Data(line.dropFirst(6).utf8))
            if let value = chunk["usage"] { usage = value }
            for choice in chunk["choices"]?.arrayValue ?? [] {
                let delta = choice["delta"]
                if let text = delta?["content"]?.stringValue {
                    events.append(.object(["type": .string("response.output_text.delta"), "delta": .string(text)]))
                }
                for call in delta?["tool_calls"]?.arrayValue ?? [] {
                    var item: [String: JSONValue] = [
                        "type": .string("function_call"), "id": .string("fc_\(UUID().uuidString)"),
                        "call_id": call["id"] ?? .null, "name": call["function"]?["name"] ?? .null,
                        "arguments": .string(""),
                    ]
                    events.append(.object(["type": .string("response.output_item.added"), "item": .object(item)]))
                    item["arguments"] = call["function"]?["arguments"] ?? .string("")
                    events.append(.object(["type": .string("response.output_item.done"), "item": .object(item)]))
                }
            }
        }
        events.append(.object(["type": .string("response.completed"), "response": .object(["usage": .object([
            "input_tokens": usage["prompt_tokens"] ?? .number(0),
            "output_tokens": usage["completion_tokens"] ?? .number(0),
            "input_tokens_details": .object(["cached_tokens": usage["prompt_tokens_details"]?["cached_tokens"] ?? .number(0)]),
        ])])]))
        return events.map { "data: \(String(decoding: try! JSONEncoder().encode($0), as: UTF8.self))\n\n" }.joined()
    }
}

extension APIClient {
    /// Saves the profile Main runs on: a custom-endpoint OpenAI profile such as the loopback
    /// mock serves chat only while it is the saved choice.
    func setChatModelChoice(profileID: String, model: String) async throws {
        let saved = try await send("PATCH", "/api/config", body: .object([
            "chat_model_choice": .object([
                "profile_id": .string(profileID),
                "model": .string(model)
            ]),
            "agent": .object(["model_selection": .string("manual")])
        ]))
        guard saved["chat_model_choice"]?["profile_id"]?.stringValue == profileID,
              saved["chat_model_choice"]?["model"]?.stringValue == model.trimmingCharacters(in: .whitespacesAndNewlines) else {
            throw APIError(message: "The server did not save the chat model choice.")
        }
    }
}
