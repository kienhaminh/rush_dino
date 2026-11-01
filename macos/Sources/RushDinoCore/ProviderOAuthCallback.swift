import Foundation
import Network

public enum ProviderOAuthCallbackError: LocalizedError, Sendable {
    case invalidRedirectURL
    case invalidTimeout
    case portUnavailable
    case timedOut
    case providerRejected
    case alreadyWaiting

    public var errorDescription: String? {
        switch self {
        case .invalidRedirectURL:
            "The provider returned an unsupported callback address."
        case .invalidTimeout:
            "The sign-in callback timeout is invalid."
        case .portUnavailable:
            "The sign-in callback port is unavailable. Close the other app using it and try again."
        case .timedOut:
            "Provider sign-in timed out. Start the connection again."
        case .providerRejected:
            "The provider declined sign-in. Return to RushDino and try again."
        case .alreadyWaiting:
            "A sign-in callback is already being received."
        }
    }
}

/// Receives one OAuth redirect on a loopback-only HTTP listener.
public final class ProviderOAuthCallback: @unchecked Sendable {
    public var redirectURL: URL {
        lock.withLock { callbackURL }
    }

    private static let maximumRequestBytes = 16 * 1024
    private static let maximumConnections = 32
    private static let connectionTimeout: TimeInterval = 8

    private let lock = NSLock()
    private let queue = DispatchQueue(label: "rushdino.provider-oauth-callback")
    private let expectedState: String
    private let path: String
    private let timeout: TimeInterval
    private var callbackURL: URL
    private var listeners: [NWListener] = []
    private var liveListeners: [ObjectIdentifier: NWListener] = [:]
    private var shutdownWaiters: [CheckedContinuation<Void, Never>] = []
    private var connections: [ObjectIdentifier: NWConnection] = [:]
    private var connectionTimeouts: [ObjectIdentifier: DispatchWorkItem] = [:]
    private var result: Result<URL, Error>?
    private var waiter: CheckedContinuation<URL, Error>?
    private var callbackClaimed = false
    private var acceptingRequests = false
    private var timeoutTask: Task<Void, Never>?

    private init(redirectURL: URL, expectedState: String, timeout: TimeInterval) {
        callbackURL = redirectURL
        self.expectedState = expectedState
        path = URLComponents(url: redirectURL, resolvingAgainstBaseURL: false)?.percentEncodedPath ?? ""
        self.timeout = timeout
    }

    public static func start(
        redirectURL: URL,
        state: String,
        timeout: TimeInterval = 295
    ) async throws -> ProviderOAuthCallback {
        try Task.checkCancellation()
        guard let components = URLComponents(url: redirectURL, resolvingAgainstBaseURL: false),
            components.scheme?.lowercased() == "http",
            let host = components.host?.lowercased(),
            ["localhost", "127.0.0.1", "::1", "[::1]"].contains(host),
            let port = components.port, (0...Int(UInt16.max)).contains(port),
            !components.percentEncodedPath.isEmpty,
            components.query == nil, components.fragment == nil,
            components.user == nil, components.password == nil,
            !state.isEmpty, state.utf8.count <= 4096
        else {
            throw ProviderOAuthCallbackError.invalidRedirectURL
        }
        guard timeout.isFinite, timeout > 0, timeout <= 3600 else {
            throw ProviderOAuthCallbackError.invalidTimeout
        }

        let receiver = ProviderOAuthCallback(redirectURL: redirectURL, expectedState: state, timeout: timeout)
        do {
            try await receiver.startListener(requestedPort: UInt16(port))
            try Task.checkCancellation()
            return receiver
        } catch {
            receiver.cancel()
            await receiver.waitForShutdown()
            if error is CancellationError { throw error }
            if let error = error as? ProviderOAuthCallbackError { throw error }
            throw ProviderOAuthCallbackError.portUnavailable
        }
    }

    public func waitForCallback() async throws -> URL {
        do {
            let callback = try await receiveCallback()
            await waitForShutdown()
            return callback
        } catch {
            if lock.withLock({ result != nil }) { await waitForShutdown() }
            throw error
        }
    }

    private func receiveCallback() async throws -> URL {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                var immediateResult: Result<URL, Error>?
                lock.withLock {
                    if let result {
                        immediateResult = result
                    } else if waiter != nil {
                        immediateResult = .failure(ProviderOAuthCallbackError.alreadyWaiting)
                    } else {
                        waiter = continuation
                    }
                }
                if let immediateResult {
                    continuation.resume(with: immediateResult)
                }
            }
        } onCancel: {
            self.cancel()
        }
    }

    public func cancel() {
        finish(.failure(CancellationError()))
    }

    private func startListener(requestedPort: UInt16) async throws {
        let parameters = NWParameters.tcp
        parameters.requiredInterfaceType = .loopback
        parameters.acceptLocalOnly = true
        let listener = try NWListener(
            using: parameters,
            on: requestedPort == 0 ? .any : NWEndpoint.Port(rawValue: requestedPort)!
        )
        listener.newConnectionHandler = { [weak self] connection in
            self?.accept(connection)
        }
        lock.withLock {
            listeners = [listener]
            liveListeners[ObjectIdentifier(listener)] = listener
        }
        let boundPort = try await waitUntilReady(listener)
        guard boundPort > 0 else { throw ProviderOAuthCallbackError.portUnavailable }
        setCallbackPort(boundPort)

        let timeoutMilliseconds = Int64(timeout * 1000)
        lock.withLock {
            guard result == nil else { return }
            acceptingRequests = true
            timeoutTask = Task { [weak self] in
                do {
                    try await Task.sleep(for: .milliseconds(timeoutMilliseconds))
                } catch {
                    return
                }
                self?.finish(.failure(ProviderOAuthCallbackError.timedOut))
            }
        }
    }

    private func waitUntilReady(_ listener: NWListener) async throws -> UInt16 {
        let gate = ListenerReadiness()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                gate.install(continuation)
                listener.stateUpdateHandler = { [weak self, weak listener] state in
                    switch state {
                    case .ready:
                        guard let port = listener?.port?.rawValue, port > 0 else {
                            gate.resolve(.failure(ProviderOAuthCallbackError.portUnavailable))
                            return
                        }
                        gate.resolve(.success(port))
                    case .waiting(let error), .failed(let error):
                        gate.resolve(.failure(error))
                    case .cancelled:
                        if let listener { self?.listenerStopped(listener) }
                        gate.resolve(.failure(CancellationError()))
                    default:
                        break
                    }
                }
                listener.start(queue: queue)
                queue.asyncAfter(deadline: .now() + 5) {
                    if gate.resolve(.failure(ProviderOAuthCallbackError.portUnavailable)) {
                        listener.cancel()
                    }
                }
            }
        } onCancel: {
            listener.cancel()
            gate.resolve(.failure(CancellationError()))
            if listener.state == .cancelled { self.listenerStopped(listener) }
        }
    }

    private func waitForShutdown() async {
        await withCheckedContinuation { continuation in
            let stopped = lock.withLock {
                if liveListeners.isEmpty { return true }
                shutdownWaiters.append(continuation)
                return false
            }
            if stopped { continuation.resume() }
        }
    }

    private func listenerStopped(_ listener: NWListener) {
        let waiters = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            liveListeners.removeValue(forKey: ObjectIdentifier(listener))
            guard liveListeners.isEmpty else { return [] }
            defer { shutdownWaiters.removeAll() }
            return shutdownWaiters
        }
        waiters.forEach { $0.resume() }
    }

    private func setCallbackPort(_ port: UInt16) {
        lock.withLock {
            guard var components = URLComponents(url: callbackURL, resolvingAgainstBaseURL: false) else { return }
            components.port = Int(port)
            if let url = components.url { callbackURL = url }
        }
    }

    private func accept(_ connection: NWConnection) {
        guard Self.isLoopbackPeer(connection.endpoint) else {
            connection.cancel()
            return
        }
        let accepted = lock.withLock { () -> Bool in
            guard result == nil, !callbackClaimed, acceptingRequests,
                connections.count < Self.maximumConnections
            else { return false }
            connections[ObjectIdentifier(connection)] = connection
            return true
        }
        guard accepted else {
            connection.cancel()
            return
        }

        connection.start(queue: queue)
        let connectionID = ObjectIdentifier(connection)
        let timeout = DispatchWorkItem { [weak self, weak connection] in
            guard let self, let connection else { return }
            self.closeConnection(connection)
        }
        lock.withLock { connectionTimeouts[connectionID] = timeout }
        queue.asyncAfter(deadline: .now() + Self.connectionTimeout, execute: timeout)
        receive(connection, buffer: Data())
    }

    private func receive(_ connection: NWConnection, buffer: Data) {
        connection.receive(
            minimumIncompleteLength: 1,
            maximumLength: Self.maximumRequestBytes + 1
        ) { [weak self] data, _, isComplete, error in
            guard let self else {
                connection.cancel()
                return
            }

            var received = buffer
            if let data { received.append(data) }
            if received.count > Self.maximumRequestBytes {
                self.respond(connection, status: 413, body: "Request is too large.")
                return
            }
            if let headerEnd = received.range(of: Data("\r\n\r\n".utf8)) {
                guard received.count == headerEnd.upperBound else {
                    self.respond(connection, status: 400, body: "Invalid sign-in response.")
                    return
                }
                self.handleRequest(connection, request: Data(received[..<headerEnd.lowerBound]))
            } else if isComplete || error != nil {
                self.closeConnection(connection)
            } else {
                self.receive(connection, buffer: received)
            }
        }
    }

    private func handleRequest(_ connection: NWConnection, request: Data) {
        guard let requestText = String(data: request, encoding: .utf8) else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }
        let lines = requestText.components(separatedBy: "\r\n")
        let requestLine = lines.first?.split(separator: " ", omittingEmptySubsequences: true) ?? []
        guard requestLine.count == 3,
            requestLine[2] == "HTTP/1.1" || requestLine[2] == "HTTP/1.0"
        else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }
        guard requestLine[0] == "GET" else {
            respond(connection, status: 405, body: "Use the provider sign-in link.")
            return
        }
        guard requestLine[1].hasPrefix("/"),
            let target = URLComponents(string: String(requestLine[1])),
            target.scheme == nil, target.host == nil,
            target.user == nil, target.password == nil,
            target.percentEncodedPath == path,
            target.fragment == nil
        else {
            respond(connection, status: 404, body: "Sign-in callback not found.")
            return
        }

        let headers = lines.dropFirst()
        var contentLengthCount = 0
        var hostCount = 0
        var validHost = false
        var hasBody = false
        for header in headers {
            let parts = header.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
            guard parts.count == 2 else {
                respond(connection, status: 400, body: "Invalid sign-in response.")
                return
            }
            let name = parts[0].trimmingCharacters(in: .whitespaces).lowercased()
            let value = parts[1].trimmingCharacters(in: .whitespaces)
            if name == "host" {
                hostCount += 1
                validHost = Self.isAllowedHostHeader(value, for: redirectURL)
            } else if name == "transfer-encoding" {
                hasBody = true
            } else if name == "content-length" {
                contentLengthCount += 1
                guard Int(value) == 0 else { hasBody = true; continue }
            }
        }
        guard hostCount == 1, validHost, contentLengthCount <= 1, !hasBody else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }

        let queryItems = target.queryItems ?? []
        var seenNames = Set<String>()
        guard queryItems.allSatisfy({ item in
            guard seenNames.insert(item.name).inserted else { return false }
            return true
        }) else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }

        let states = queryItems.filter { $0.name == "state" }
        guard states.count == 1, states[0].value == expectedState else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }
        let codes = queryItems.filter { $0.name == "code" }
        let errors = queryItems.filter { $0.name == "error" }
        guard (codes.count == 1 && !(codes[0].value ?? "").isEmpty && errors.isEmpty)
                || (errors.count == 1 && !(errors[0].value ?? "").isEmpty && codes.isEmpty)
        else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }
        guard claimCallback() else {
            respond(connection, status: 400, body: "Invalid sign-in response.")
            return
        }

        if !errors.isEmpty {
            respond(
                connection,
                status: 200,
                body: "Sign-in was not completed. Return to RushDino."
            ) { [weak self] in
                self?.finish(.failure(ProviderOAuthCallbackError.providerRejected))
            }
            return
        }

        guard var callbackComponents = URLComponents(url: redirectURL, resolvingAgainstBaseURL: false) else {
            closeConnection(connection)
            finish(.failure(ProviderOAuthCallbackError.invalidRedirectURL))
            return
        }
        callbackComponents.percentEncodedQuery = target.percentEncodedQuery
        guard let callback = callbackComponents.url else {
            closeConnection(connection)
            finish(.failure(ProviderOAuthCallbackError.invalidRedirectURL))
            return
        }
        respond(connection, status: 200, body: "Sign-in response received. You can return to RushDino.") { [weak self] in
            self?.finish(.success(callback))
        }
    }

    private func claimCallback() -> Bool {
        lock.withLock {
            guard result == nil, !callbackClaimed else { return false }
            callbackClaimed = true
            return true
        }
    }

    private func respond(
        _ connection: NWConnection,
        status: Int,
        body: String,
        afterSend: (@Sendable () -> Void)? = nil
    ) {
        let bodyData = Data(body.utf8)
        let reason = switch status {
        case 200: "OK"
        case 404: "Not Found"
        case 405: "Method Not Allowed"
        case 413: "Payload Too Large"
        default: "Bad Request"
        }
        var response = Data(
            "HTTP/1.1 \(status) \(reason)\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: \(bodyData.count)\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n".utf8
        )
        response.append(bodyData)
        connection.send(content: response, completion: .contentProcessed { [weak self] _ in
            connection.cancel()
            self?.removeConnection(connection)
            afterSend?()
        })
    }

    private func closeConnection(_ connection: NWConnection) {
        connection.cancel()
        removeConnection(connection)
    }

    private func removeConnection(_ connection: NWConnection) {
        let timeout = lock.withLock {
            let id = ObjectIdentifier(connection)
            connections.removeValue(forKey: id)
            defer { connectionTimeouts.removeValue(forKey: id) }
            return connectionTimeouts[id]
        }
        timeout?.cancel()
    }

    private func finish(_ result: Result<URL, Error>) {
        let stopped = lock.withLock { () -> ([NWListener], [NWConnection], [DispatchWorkItem], CheckedContinuation<URL, Error>?)? in
            guard self.result == nil else { return nil }
            self.result = result
            timeoutTask?.cancel()
            timeoutTask = nil
            let listeners = self.listeners
            let connections = Array(self.connections.values)
            let connectionTimeouts = Array(self.connectionTimeouts.values)
            self.listeners.removeAll()
            self.connections.removeAll()
            self.connectionTimeouts.removeAll()
            let waiter = self.waiter
            self.waiter = nil
            return (listeners, connections, connectionTimeouts, waiter)
        }
        guard let stopped else { return }
        stopped.0.forEach { $0.cancel() }
        stopped.1.forEach { $0.cancel() }
        stopped.2.forEach { $0.cancel() }
        stopped.3?.resume(with: result)
    }

    private static func isLoopbackPeer(_ endpoint: NWEndpoint) -> Bool {
        guard case .hostPort(let host, _) = endpoint else { return false }
        switch host {
        case .ipv4(let address):
            return address == .loopback
        case .ipv6(let address):
            return address == .loopback || address == IPv6Address("::ffff:127.0.0.1")
        default:
            return false
        }
    }

    private static func isAllowedHostHeader(_ header: String, for callbackURL: URL) -> Bool {
        guard let components = URLComponents(url: callbackURL, resolvingAgainstBaseURL: false),
            let host = components.host?.lowercased(),
            let port = components.port
        else {
            return false
        }
        let hostHeader = host == "::1" ? "[::1]" : host
        let expected = port == 80 ? hostHeader : "\(hostHeader):\(port)"
        return header.lowercased() == expected
    }
}

private final class ListenerReadiness: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<UInt16, Error>?
    private var result: Result<UInt16, Error>?

    func install(_ continuation: CheckedContinuation<UInt16, Error>) {
        let immediateResult = lock.withLock { () -> Result<UInt16, Error>? in
            if let result = self.result { return result }
            self.continuation = continuation
            return nil
        }
        if let immediateResult { continuation.resume(with: immediateResult) }
    }

    @discardableResult
    func resolve(_ result: Result<UInt16, Error>) -> Bool {
        let (resolved, continuation) = lock.withLock { () -> (Bool, CheckedContinuation<UInt16, Error>?) in
            guard self.result == nil else { return (false, nil) }
            self.result = result
            let continuation = self.continuation
            defer { self.continuation = nil }
            return (true, continuation)
        }
        continuation?.resume(with: result)
        return resolved
    }
}
