import Foundation
import Network
import os
import RushDinoCore

/// An OpenAI-compatible `/v1/chat/completions` on a loopback port that
/// answers each request with the SSE events `reply` builds for it.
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
        let events = Data(reply(JSONValue.parse(body)).utf8)
        var response = Data(("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"
            + "Content-Length: \(events.count)\r\nConnection: close\r\n\r\n").utf8)
        response.append(events)
        connection.send(content: response, completion: .contentProcessed { _ in connection.cancel() })
    }
}
