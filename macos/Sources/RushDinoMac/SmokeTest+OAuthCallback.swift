import Foundation
import RushDinoCore

/// Failure modes to probe: the listener may report ready before bind completes, lose a callback
/// that arrives before its waiter is installed, accept a wrong path/method/state or ambiguous
/// duplicate states, resolve more than once, bind the wrong localhost family, retain its port
/// after cancellation/timeout, or leave an unusable session after an invalid callback.
@MainActor
func oauthCallbackRoundTrip(_ store: AppStore, api: APIClient) async throws -> JSONValue {
    let profilesBefore = try await api.getJSON("/api/profiles").arrayValue ?? []
    let existingIDs = Set(profilesBefore.compactMap { $0["id"]?.stringValue })
    var createdProfileID: String?
    do {
        let session = try await api.prepareProviderOAuth(.openai)
        if !existingIDs.contains(session.profileID) { createdProfileID = session.profileID }
        guard session.providerKind == .openai, !session.sessionID.isEmpty,
              let components = URLComponents(url: session.authURL, resolvingAgainstBaseURL: false),
              components.queryItems?.filter({ $0.name == "redirect_uri" }).count == 1,
              components.queryItems?.first(where: { $0.name == "redirect_uri" })?.value
                == "http://localhost:1455/auth/callback",
              components.queryItems?.filter({ $0.name == "state" }).count == 1,
              let state = components.queryItems?.first(where: { $0.name == "state" })?.value,
              !state.isEmpty else {
            throw APIError(message: "OAuth callback: live server session lacks the fixed redirect or state")
        }
        let liveConnection = try ProviderOAuthConnection(session: session)
        guard liveConnection.callbackURL.absoluteString == "http://localhost:1455/auth/callback",
              liveConnection.phase == .preparing else {
            throw APIError(message: "OAuth callback: live session did not validate its production callback")
        }

        let invalidAuthURL = URL(string:
            "https://auth.openai.com/oauth/authorize?redirect_uri=http%3A%2F%2Fevil.example%2Fcallback&state=smoke"
        )!
        let invalidSession = ProviderOAuthSession(
            profileID: session.profileID,
            providerKind: .openai,
            sessionID: session.sessionID,
            authURL: invalidAuthURL
        )
        var invalidRedirectRejected = false
        do {
            _ = try ProviderOAuthConnection(session: invalidSession)
        } catch is APIError {
            invalidRedirectRejected = true
        }
        guard invalidRedirectRejected else {
            throw APIError(message: "OAuth callback: unsupported redirect URI was accepted")
        }

        let tcpEvidence = try await oauthCallbackTCPRoundTrip()
        if let createdProfileID { try await api.deleteProfile(id: createdProfileID) }
        await store.reloadSettings()
        var evidence = tcpEvidence.objectValue ?? [:]
        evidence["liveSessionValidated"] = .bool(true)
        evidence["invalidSessionRejectedBeforeBind"] = .bool(invalidRedirectRejected)
        return .object(evidence)
    } catch {
        if let createdProfileID { try? await api.deleteProfile(id: createdProfileID) }
        await store.reloadSettings()
        throw error
    }
}

@MainActor
private func oauthCallbackTCPRoundTrip() async throws -> JSONValue {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "OAuth callback: \(message)") }
    }

    func makeURL(host: String, port: Int, path: String = "/auth/callback") throws -> URL {
        var components = URLComponents()
        components.scheme = "http"
        components.host = host == "::1" ? "[::1]" : host
        components.port = port
        components.path = path
        guard let url = components.url else { throw APIError(message: "OAuth callback: invalid smoke URL") }
        return url
    }

    func addingQuery(_ items: [URLQueryItem], to base: URL, path: String? = nil) throws -> URL {
        guard var components = URLComponents(url: base, resolvingAgainstBaseURL: false) else {
            throw APIError(message: "OAuth callback: invalid listener URL")
        }
        if let path { components.path = path }
        components.queryItems = items
        guard let url = components.url else { throw APIError(message: "OAuth callback: invalid request URL") }
        return url
    }

    func response(_ url: URL, method: String = "GET") async throws -> (status: Int, body: String) {
        var request = URLRequest(url: url, timeoutInterval: 5)
        request.httpMethod = method
        if method != "GET" { request.httpBody = Data() }
        let (data, rawResponse) = try await URLSession.shared.data(for: request)
        guard let response = rawResponse as? HTTPURLResponse else {
            throw APIError(message: "OAuth callback: listener returned no HTTP response")
        }
        return (response.statusCode, String(data: data, encoding: .utf8) ?? "")
    }

    func status(_ url: URL, method: String = "GET") async throws -> Int {
        try await response(url, method: method).status
    }

    func queryValue(_ name: String, in url: URL) -> String? {
        URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
            .first(where: { $0.name == name })?.value
    }

    func waitFor(_ condition: String, until ready: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(5)
        while !ready(), Date() < deadline {
            try await Task.sleep(for: .milliseconds(1))
        }
        try check(ready(), "timed out waiting for \(condition)")
    }

    var listeners: [ProviderOAuthCallback] = []
    defer { listeners.forEach { $0.cancel() } }

    let connectionState = "callback-smoke-connection-state"
    let connectionCode = "smoke-code/plus+percent%2F"
    let connection = ProviderOAuthConnection(
        redirectURL: try makeURL(host: "127.0.0.1", port: 0),
        state: connectionState
    )
    var completionCount = 0
    var receivedRedirect: String?
    var completionGate: CheckedContinuation<Bool, Never>?
    defer {
        completionGate?.resume(returning: false)
        connection.cancel()
    }

    print("smoke: oauth callback stage connection-valid-start")
    try await connection.start()
    try check(connection.phase == .waiting, "connection did not become ready after binding")
    connection.receive { redirect in
        completionCount += 1
        receivedRedirect = redirect
        guard completionCount == 1 else { return false }
        return await withCheckedContinuation { continuation in
            completionGate = continuation
        }
    }

    let connectionCallback = try addingQuery([
        URLQueryItem(name: "code", value: connectionCode),
        URLQueryItem(name: "state", value: connectionState),
    ], to: connection.callbackURL)
    let callbackResponse = Task { try await status(connectionCallback) }
    try await waitFor("the connecting phase", until: { connection.phase == .connecting })
    try check(completionCount == 1, "callback completion did not start exactly once")
    guard let receivedRedirect, let deliveredURL = URL(string: receivedRedirect) else {
        throw APIError(message: "OAuth callback: valid callback was not delivered")
    }
    try check(queryValue("code", in: deliveredURL) == connectionCode
              && queryValue("state", in: deliveredURL) == connectionState,
              "connection did not forward the callback values intact")
    completionGate?.resume(returning: true)
    completionGate = nil
    let callbackStatus = try await callbackResponse.value
    try await waitFor("the connected phase", until: { connection.phase == .connected })
    try check((200..<300).contains(callbackStatus), "valid callback did not receive success")

    do { _ = try await status(connectionCallback) } catch { }
    try check(completionCount == 1, "duplicate callback invoked completion more than once")

    let failedConnection = ProviderOAuthConnection(
        redirectURL: try makeURL(host: "127.0.0.1", port: 0), state: "failed-state"
    )
    var failedCompletionCount = 0
    print("smoke: oauth callback stage completion-failure-start")
    try await failedConnection.start()
    failedConnection.receive { _ in
        failedCompletionCount += 1
        return false
    }
    let failedCallback = try addingQuery([
        URLQueryItem(name: "code", value: "failed-smoke-code"),
        URLQueryItem(name: "state", value: "failed-state"),
    ], to: failedConnection.callbackURL)
    let failedStatus = try await status(failedCallback)
    try await waitFor("the failed phase", until: { failedConnection.phase == .failed })
    let completionFailureStayedFailed = failedConnection.phase == .failed && failedCompletionCount == 1
    try check((200..<300).contains(failedStatus) && completionFailureStayedFailed,
              "a rejected completion did not leave the connection failed")
    failedConnection.cancel()

    let suspendedConnection = ProviderOAuthConnection(
        redirectURL: try makeURL(host: "127.0.0.1", port: 0), state: "suspended-state"
    )
    var suspendedGate: CheckedContinuation<Bool, Never>?
    var suspendedCompletionReturned = false
    defer {
        suspendedGate?.resume(returning: false)
        suspendedConnection.cancel()
    }
    print("smoke: oauth callback stage suspended-cancel-start")
    try await suspendedConnection.start()
    suspendedConnection.receive { _ in
        let result = await withCheckedContinuation { continuation in
            suspendedGate = continuation
        }
        suspendedCompletionReturned = true
        return result
    }
    let suspendedCallback = try addingQuery([
        URLQueryItem(name: "code", value: "suspended-smoke-code"),
        URLQueryItem(name: "state", value: "suspended-state"),
    ], to: suspendedConnection.callbackURL)
    let suspendedRequest = Task { try? await status(suspendedCallback) }
    try await waitFor("the suspended connecting phase", until: { suspendedConnection.phase == .connecting })
    suspendedConnection.cancel()
    suspendedGate?.resume(returning: true)
    suspendedGate = nil
    try await waitFor("the suspended completion to return", until: { suspendedCompletionReturned })
    _ = await suspendedRequest.value
    try check(suspendedConnection.phase == .cancelled,
              "a suspended completion changed a cancelled connection to success")

    let listenerState = "callback-smoke-listener-state"
    print("smoke: oauth callback stage listener-invalid-cases-start")
    let listener = try await ProviderOAuthCallback.start(
        redirectURL: makeURL(host: "127.0.0.1", port: 0), state: listenerState
    )
    listeners.append(listener)
    let listenerURL = listener.redirectURL

    var occupiedPortRejected = false
    do {
        print("smoke: oauth callback stage occupied-port-probe")
        let duplicate = try await ProviderOAuthCallback.start(redirectURL: listenerURL, state: "other-state")
        duplicate.cancel()
    } catch ProviderOAuthCallbackError.portUnavailable {
        occupiedPortRejected = true
    }
    try check(occupiedPortRejected, "occupied callback port was accepted")

    let invalidRequests: [(String, URL, String, Int)] = [
        ("wrong state", try addingQuery([
            URLQueryItem(name: "code", value: "invalid"),
            URLQueryItem(name: "state", value: "wrong-state"),
        ], to: listenerURL), "GET", 400),
        ("missing state", try addingQuery([
            URLQueryItem(name: "code", value: "invalid"),
        ], to: listenerURL), "GET", 400),
        ("duplicate state", try addingQuery([
            URLQueryItem(name: "code", value: "invalid"),
            URLQueryItem(name: "state", value: listenerState),
            URLQueryItem(name: "state", value: listenerState),
        ], to: listenerURL), "GET", 400),
        ("empty code", try addingQuery([
            URLQueryItem(name: "code", value: ""),
            URLQueryItem(name: "state", value: listenerState),
        ], to: listenerURL), "GET", 400),
        ("duplicate code", try addingQuery([
            URLQueryItem(name: "code", value: "one"),
            URLQueryItem(name: "code", value: "two"),
            URLQueryItem(name: "state", value: listenerState),
        ], to: listenerURL), "GET", 400),
        ("wrong path", try addingQuery([
            URLQueryItem(name: "code", value: "invalid"),
            URLQueryItem(name: "state", value: listenerState),
        ], to: listenerURL, path: "/wrong"), "GET", 404),
        ("wrong method", try addingQuery([
            URLQueryItem(name: "code", value: "invalid"),
            URLQueryItem(name: "state", value: listenerState),
        ], to: listenerURL), "POST", 405),
    ]
    for (name, url, method, expectedStatus) in invalidRequests {
        let response = try await status(url, method: method)
        try check(response == expectedStatus, "listener returned an unexpected status for \(name)")
    }

    let listenerCode = "smoke-code/plus+percent%2F"
    let validListenerCallback = try addingQuery([
        URLQueryItem(name: "code", value: listenerCode),
        URLQueryItem(name: "state", value: listenerState),
    ], to: listenerURL)
    let listenerResponse = try await status(validListenerCallback)
    let receivedCallback = try await listener.waitForCallback()
    try check((200..<300).contains(listenerResponse)
              && queryValue("code", in: receivedCallback) == listenerCode
              && queryValue("state", in: receivedCallback) == listenerState,
              "invalid requests made the valid callback unusable or changed its values")

    let denialState = "callback-smoke-denial-state"
    print("smoke: oauth callback stage provider-denial-start")
    let denialListener = try await ProviderOAuthCallback.start(
        redirectURL: makeURL(host: "127.0.0.1", port: 0), state: denialState
    )
    listeners.append(denialListener)
    let privateDescription = "callback-smoke-private-description"
    let denialCallback = try addingQuery([
        URLQueryItem(name: "error", value: "access_denied"),
        URLQueryItem(name: "error_description", value: privateDescription),
        URLQueryItem(name: "state", value: denialState),
    ], to: denialListener.redirectURL)
    let denialResponse = try await response(denialCallback)
    var providerRejectionObserved = false
    do {
        _ = try await denialListener.waitForCallback()
    } catch ProviderOAuthCallbackError.providerRejected {
        providerRejectionObserved = true
    }
    try check(denialResponse.status == 200
              && !denialResponse.body.contains(privateDescription)
              && providerRejectionObserved,
              "provider denial was not handled without echoing its description")
    print("smoke: oauth callback stage denial-port-retry")
    let denialRetry = try await ProviderOAuthCallback.start(
        redirectURL: denialListener.redirectURL, state: "denial-retry-state"
    )
    listeners.append(denialRetry)
    let denialRetryCallback = try addingQuery([
        URLQueryItem(name: "code", value: "denial-retry-code"),
        URLQueryItem(name: "state", value: "denial-retry-state"),
    ], to: denialRetry.redirectURL)
    let denialRetryResponse = try await status(denialRetryCallback)
    let denialRetryDelivered = try await denialRetry.waitForCallback()
    let denialPortReleased = (200..<300).contains(denialRetryResponse)
        && queryValue("state", in: denialRetryDelivered) == "denial-retry-state"
    try check(denialPortReleased,
              "provider denial did not release its callback port")

    let cancelledConnection = ProviderOAuthConnection(
        redirectURL: try makeURL(host: "127.0.0.1", port: 0), state: "late-state"
    )
    var lateCompletionCount = 0
    print("smoke: oauth callback stage cancel-late-start")
    try await cancelledConnection.start()
    let cancelledURL = cancelledConnection.callbackURL
    cancelledConnection.receive { _ in
        lateCompletionCount += 1
        return true
    }
    cancelledConnection.cancel()
    try check(cancelledConnection.phase == .cancelled, "cancel did not set the cancelled phase")
    let lateCallback = try addingQuery([
        URLQueryItem(name: "code", value: "late-smoke-code"),
        URLQueryItem(name: "state", value: "late-state"),
    ], to: cancelledURL)
    do { _ = try await status(lateCallback) } catch { }
    try check(lateCompletionCount == 0, "late callback completed a cancelled connection")

    print("smoke: oauth callback stage cancel-port-retry")
    let cancelRetry = try await ProviderOAuthCallback.start(redirectURL: cancelledURL, state: "retry-state")
    listeners.append(cancelRetry)
    let cancelRetryCallback = try addingQuery([
        URLQueryItem(name: "code", value: "retry-smoke-code"),
        URLQueryItem(name: "state", value: "retry-state"),
    ], to: cancelRetry.redirectURL)
    let cancelRetryStatus = try await status(cancelRetryCallback)
    let cancelRetryDelivered = try await cancelRetry.waitForCallback()
    try check((200..<300).contains(cancelRetryStatus)
              && queryValue("state", in: cancelRetryDelivered) == "retry-state",
              "cancelled listener did not release its port for a retry")

    print("smoke: oauth callback stage timeout-start")
    let timed = try await ProviderOAuthCallback.start(
        redirectURL: makeURL(host: "127.0.0.1", port: 0), state: "timeout-state", timeout: 0.25
    )
    listeners.append(timed)
    var timeoutObserved = false
    do {
        _ = try await timed.waitForCallback()
    } catch ProviderOAuthCallbackError.timedOut {
        timeoutObserved = true
    }
    try check(timeoutObserved, "callback wait did not report its configured timeout")
    print("smoke: oauth callback stage timeout-port-retry")
    let timeoutRetry = try await ProviderOAuthCallback.start(
        redirectURL: timed.redirectURL, state: "timeout-retry", timeout: 5
    )
    listeners.append(timeoutRetry)

    let timeoutRetryCallback = try addingQuery([
        URLQueryItem(name: "code", value: "timeout-smoke-code"),
        URLQueryItem(name: "state", value: "timeout-retry"),
    ], to: timeoutRetry.redirectURL)
    let timeoutRetryStatus = try await status(timeoutRetryCallback)
    let timeoutRetryDelivered = try await timeoutRetry.waitForCallback()
    try check((200..<300).contains(timeoutRetryStatus)
              && queryValue("state", in: timeoutRetryDelivered) == "timeout-retry",
              "timed-out listener did not release its port")

    var addressEvidence: [String: JSONValue] = [:]
    for host in ["127.0.0.1", "::1"] {
        let family = host == "::1" ? "ipv6" : "ipv4"
        let state = "callback-smoke-\(family)"
        print("smoke: oauth callback stage \(family)-listener-start")
        let listener = try await ProviderOAuthCallback.start(
            redirectURL: makeURL(host: host, port: 0), state: state
        )
        listeners.append(listener)
        let code = "smoke-\(family)-code"
        let callbackURL = try addingQuery([
            URLQueryItem(name: "code", value: code),
            URLQueryItem(name: "state", value: state),
        ], to: listener.redirectURL)
        let response = try await status(callbackURL)
        let delivered = try await listener.waitForCallback()
        try check((200..<300).contains(response)
                  && queryValue("code", in: delivered) == code
                  && queryValue("state", in: delivered) == state,
                  "callback failed over localhost family \(family)")
        addressEvidence[family] = .bool(true)
    }

    print("smoke: OAuth callback TCP flow, validation, cancellation, timeout, port reuse, IPv4 and IPv6 ok")
    return .object([
        "connectionDeliveredOnce": .bool(true),
        "callbackValuesIntact": .bool(true),
        "invalidRequestsRejected": .number(Double(invalidRequests.count)),
        "invalidRequestsPreservedFlow": .bool(true),
        "denialRejectedAndPortReleased": .bool(providerRejectionObserved && denialPortReleased),
        "completionFailureStayedFailed": .bool(completionFailureStayedFailed),
        "cancelledSuspendedCompletionStayedCancelled": .bool(suspendedConnection.phase == .cancelled),
        "occupiedPortRejected": .bool(occupiedPortRejected),
        "cancelledLateCallbackIgnored": .bool(lateCompletionCount == 0),
        "cancelRetryReusedPort": .bool(true),
        "timeoutReleasedPort": .bool(true),
        "addresses": .object(addressEvidence),
    ])
}
