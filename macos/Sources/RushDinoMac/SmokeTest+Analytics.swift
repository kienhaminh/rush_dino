import Foundation
import Network
import os
import RushDinoCore

private let alphaModel = "gpt-4.1-mini"
private let betaModel = "gpt-4.1"

/// Drives the Metrics token analytics against two mock models through the
/// same Core calls and view state the screen uses: the prompt breakdown, a
/// comparison of the two models, a bottleneck item opened in the trace panel,
/// and the conversation's Epochs. Writes `$RUSHDINO_HOME/smoke-token-analytics.json`.
func tokenAnalyticsRoundTrip(_ api: APIClient) async throws {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "token analytics: \(message)") }
    }
    let mock = try MockProvider()
    let port = try await mock.start()
    defer { mock.stop() }
    let base = "http://127.0.0.1:\(port)/v1"
    var profileIDs: [String] = []
    for model in [alphaModel, betaModel] {
        let profile = try await api.createProfile(ProfileDraft(
            name: "Smoke \(model)", providerKind: .openai, defaultModel: model, baseURL: base, apiKey: "sk-smoke"
        ))
        guard let id = profile["id"]?.stringValue else { throw APIError(message: "token analytics: profile has no id") }
        profileIDs.append(id)
    }
    for round in 1...2 {
        for (index, id) in profileIDs.enumerated() {
            try await api.setDefaultProfile(id: id)
            let reply = try await api.postJSON("/api/chat", body: .object([
                "message": .string("Analytics question \(round) for model \(index)."),
            ]))
            try check(reply["status"]?.stringValue == "completed", "chat turn returned \(reply)")
        }
    }

    let turnCalls = CohortFilter(purposes: ["chat", "tool_loop"])
    var comparison: CompareResponse?
    for _ in 0..<50 {
        let response = try await api.compareCohorts(
            shared: turnCalls, a: CohortFilter(model: alphaModel), b: CohortFilter(model: betaModel)
        )
        if response.a?.figures.turns == 2, response.b?.figures.calls == 4, response.b?.figures.toolCalls == 2 {
            comparison = response
            break
        }
        try await Task.sleep(for: .milliseconds(200))
    }
    guard let comparison, let delta = comparison.delta else {
        throw APIError(message: "token analytics: spans for four turns never arrived")
    }
    try check(delta.tokensPerTurn.prompt == 2_800, "prompt/turn delta \(DeltaFormat.tokens(delta.tokensPerTurn.prompt))")
    try check(delta.llmIterationsPerTurn == 1, "iterations delta \(DeltaFormat.decimal(delta.llmIterationsPerTurn))")
    print("smoke: compare \(alphaModel) vs \(betaModel): prompt/turn \(DeltaFormat.tokens(delta.tokensPerTurn.prompt)), "
        + "cache hit \(DeltaFormat.points(delta.cacheHitRate))")

    let analytics = await TokenAnalytics()
    let since = MetricsRange.day.since()
    await MainActor.run { analytics.section = .breakdown; analytics.breakdownDimension = .model }
    await analytics.load(api: api, since: since)
    let breakdown = await MainActor.run { analytics.breakdownGroups }
    try check(Set(breakdown.compactMap(\.key)).isSuperset(of: [alphaModel, betaModel]), "breakdown groups \(breakdown.map(\.id))")
    try check(breakdown.allSatisfy { !$0.figures.meanPromptBreakdown.isEmpty }, "a model has no prompt breakdown")

    await MainActor.run { analytics.section = .compare }
    await analytics.load(api: api, since: since)
    let (paneComparison, paneA, paneB, paneError) = await MainActor.run {
        (analytics.comparison, analytics.cohortA.model, analytics.cohortB.model, analytics.error)
    }
    try check(paneError == nil, "compare pane error \(paneError ?? "")")
    try check(Set([paneA, paneB].compactMap { $0 }) == [alphaModel, betaModel], "compare pane picked \(paneA ?? "-") vs \(paneB ?? "-")")
    try check(paneComparison?.a?.figures.turns == 2 && paneComparison?.b?.figures.turns == 2, "compare pane turns")

    await MainActor.run { analytics.section = .bottlenecks }
    await analytics.load(api: api, since: since)
    guard let ranked = await MainActor.run(body: { analytics.bottlenecks }) else {
        throw APIError(message: "token analytics: no bottlenecks")
    }
    try check(ranked.tools.first?.name == "memory_search", "top tool \(ranked.tools.first?.name ?? "none")")
    guard let loop = ranked.loops.first else { throw APIError(message: "token analytics: no ranked loop") }
    try check(loop.llmCalls == 2 && loop.toolCalls == 1, "top loop \(loop.llmCalls) calls, \(loop.toolCalls) tools")
    let browser = await TraceBrowser(api: api, target: TraceTarget(traceID: loop.traceId, scope: TraceQuery()))
    await browser.loadDetail()
    let (opened, rows) = await MainActor.run { (browser.detail?.traceId, browser.rows.count) }
    try check(opened == loop.traceId && rows > 0, "bottleneck trace opened \(opened ?? "nothing")")
    print("smoke: bottleneck loop opened trace \(loop.traceId) (\(rows) spans)")

    await MainActor.run { analytics.section = .epochs }
    await analytics.load(api: api, since: since)
    let (epochs, epochDiff) = await MainActor.run { (analytics.epochs, analytics.epochDiff) }
    try check(!epochs.isEmpty, "desktop has no Epoch history")
    try check(epochDiff != nil, "no Epoch diff loaded")
    print("smoke: epochs ok (\(epochs.count) bound, diff empty: \(epochDiff?.empty == true))")

    for id in profileIDs {
        try await api.deleteProfile(id: id)
    }
    if let home = ProcessInfo.processInfo.environment["RUSHDINO_HOME"] {
        let raw = try await api.getJSON(MetricsQueries.compare(
            shared: turnCalls, a: CohortFilter(model: alphaModel), b: CohortFilter(model: betaModel)
        ))
        let rawBottlenecks = try await api.getJSON(MetricsQueries.bottlenecks(filter: CohortFilter()))
        let artifact: JSONValue = .object([
            "comparison": raw,
            "breakdownGroups": .array(breakdown.map { .string($0.id) }),
            "bottlenecks": rawBottlenecks,
            "openedTrace": .object(["traceId": .string(loop.traceId), "rows": .number(Double(rows))]),
            "epochs": .array(epochs.map { .string($0.epochId) }),
            "providerRequests": .number(Double(mock.requests)),
        ])
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let url = URL(fileURLWithPath: home).appendingPathComponent("smoke-token-analytics.json")
        try encoder.encode(artifact).write(to: url)
        print("smoke: token analytics artifact \(url.path)")
    }
}

/// An OpenAI-compatible `/v1/chat/completions` on a loopback port: `gpt-4.1`
/// calls `memory_search` once per turn, other models answer directly, and each
/// model reports fixed usage.
private final class MockProvider: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "smoke.mock-provider")
    private let lock = NSLock()
    private var served = 0

    var requests: Int { lock.withLock { served } }

    init() throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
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
        let model = request["model"]?.stringValue ?? ""
        let messages = request["messages"]?.arrayValue ?? []
        let hasTools = !(request["tools"]?.arrayValue ?? []).isEmpty
        let lastRole = messages.last?["role"]?.stringValue
        let delta: String
        if hasTools, model == betaModel, lastRole == "user" {
            let id = "call_\(UUID().uuidString.prefix(8))"
            delta = #"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"\#(id)","type":"function","function":{"name":"memory_search","arguments":"{\"query\":\"release\"}"}}]},"finish_reason":"tool_calls"}]}"#
        } else if hasTools {
            delta = #"{"choices":[{"index":0,"delta":{"content":"Done."},"finish_reason":"stop"}]}"#
        } else {
            delta = #"{"choices":[{"index":0,"delta":{"content":"{\"triples\": []}"},"finish_reason":"stop"}]}"#
        }
        let (prompt, completion, cached) = model == alphaModel ? (1_200, 30, 400) : (2_000, 50, 0)
        let usage = #"{"choices":[],"usage":{"prompt_tokens":\#(prompt),"completion_tokens":\#(completion),"total_tokens":\#(prompt + completion),"prompt_tokens_details":{"cached_tokens":\#(cached)}}}"#
        let events = Data("data: \(delta)\n\ndata: \(usage)\n\ndata: [DONE]\n\n".utf8)
        var response = Data(("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"
            + "Content-Length: \(events.count)\r\nConnection: close\r\n\r\n").utf8)
        response.append(events)
        connection.send(content: response, completion: .contentProcessed { _ in connection.cancel() })
    }
}
