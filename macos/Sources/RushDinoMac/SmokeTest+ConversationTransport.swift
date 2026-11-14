import Foundation
import RushDinoCore

/// Offline native transport acceptance, isolated from unrelated feature smoke checks.
@MainActor
func chatTransportRoundTrip(_ api: APIClient) async throws {
    let mock = try SmokeMockProvider { _ in
        let delta = #"{"choices":[{"index":0,"delta":{"content":"Native transport accepted."},"finish_reason":"stop"}]}"#
        return SmokeMockProvider.events(delta: delta, prompt: 100, completion: 8)
    }
    let port = try await mock.start()
    defer { mock.stop() }
    let profile = try await api.createProfile(ProfileDraft(
        name: "Native transport", providerKind: .openai, defaultModel: "gpt-6.1-terra",
        baseURL: "http://127.0.0.1:\(port)/v1", apiKey: "sk-smoke"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "transport: missing profile") }
    try await api.setChatModelChoice(profileID: profileID, model: "gpt-6.1-terra")

    let store = AppStore()
    store.api = api
    store.booted = true
    defer { store.shutdown() }
    await store.loadProfiles()
    await store.reloadHistory()
    guard store.canSendChat, let feed = store.conversationFeed else { throw APIError(message: "transport: native chat not ready") }
    feed.start()
    try await settle { feed.connected }
    store.sendMessage("NATIVE_SSE_TRANSPORT")
    try await settle {
        feed.state?.activeRun == nil
            && feed.messages.contains { $0.content == "NATIVE_SSE_TRANSPORT" }
            && feed.messages.contains { $0.content.contains("Native transport accepted.") }
    }
    guard feed.connected, Set(feed.messages.map(\.id)).count == feed.messages.count else {
        throw APIError(message: "transport: SSE did not retain unique durable messages")
    }
    print("smoke: native AppStore HTTP submission and SSE durable assistant reply ok")

    feed.stop()
    let offline = try await api.submitChat("NATIVE_DISCONNECTED_TRANSPORT", conversationID: "desktop")
    let finished = try await api.getJSON("/api/runs/\(APIClient.pathSegment(offline.id))/wait?timeoutMs=10000&requireTerminal=true")
    guard finished["state"]?.stringValue == "completed" else { throw APIError(message: "transport: disconnected run failed") }
    let restored = ConversationFeed(api: api, conversationID: "desktop")
    defer { restored.stop() }
    await restored.refresh()
    guard restored.messages.contains(where: { $0.content == "NATIVE_DISCONNECTED_TRANSPORT" }),
          restored.messages.filter({ $0.role == .user }).count == 2,
          let cursor = restored.cursor else {
        throw APIError(message: "transport: reopening lost history or replayed a mutation")
    }
    try await api.send("POST", "/api/sessions/desktop/reset")
    do {
        _ = try await api.conversationUpdates("desktop", cursor: cursor)
        throw APIError(message: "transport: reset did not expire the updates cursor")
    } catch let error as APIError where error.statusCode == 409 && error.code == "conversation_resync_required" {
        // The same native reader must recover without replaying either submission.
    }
    await restored.refresh()
    guard restored.error == nil, restored.messages.isEmpty else { throw APIError(message: "transport: resync retained reset history") }
    print("smoke: native disconnect/reopen, no mutation replay, and 409 snapshot replacement ok")

    let failing = try await api.createProfile(ProfileDraft(
        name: "Native transport failure", providerKind: .openai, defaultModel: "gpt-6.1-terra",
        baseURL: "http://127.0.0.1:9/v1", apiKey: "sk-smoke"
    ))
    guard let failingID = failing["id"]?.stringValue else { throw APIError(message: "transport: missing failure profile") }
    try await api.setChatModelChoice(profileID: failingID, model: "gpt-6.1-terra")
    let failingStore = AppStore()
    failingStore.api = api
    failingStore.booted = true
    defer { failingStore.shutdown() }
    await failingStore.loadProfiles()
    await failingStore.reloadHistory()
    failingStore.conversationFeed?.start()
    failingStore.sendMessage("NATIVE_EXPECT_FAILURE")
    try await settle { !failingStore.isSending && failingStore.error != nil }
    let failedRuns = try await api.getJSON("/api/runs?conversationId=desktop&kind=assistant&limit=1")
    guard let failed = failedRuns["items"]?.arrayValue?.first,
          failed["state"]?.stringValue == "failed",
          let terminalError = failed["error"]?.stringValue,
          failingStore.error == terminalError else {
        throw APIError(message: "transport: native chat did not surface the terminal provider error")
    }
    failingStore.dismissError()
    await failingStore.reloadHistory()
    guard failingStore.error == nil else { throw APIError(message: "transport: historical failure reopened a dismissed error") }
    print("smoke: native AppStore surfaced the terminal provider error once; dismissal survived reconciliation")

    let lateFeed = ConversationFeed(api: api, conversationID: "desktop")
    defer { lateFeed.stop() }
    var failures: [String] = []
    lateFeed.onRunFailure = { failures.append($0.error ?? "missing error") }
    await lateFeed.refresh()
    let staleAdmission: JSONValue = .object(["id": failed["id"] ?? .null, "state": .string("running")])
    lateFeed.observeAdmission(try JSONDecoder().decode(ConversationRun.self, from: JSONEncoder().encode(staleAdmission)))
    await lateFeed.refresh()
    await lateFeed.refresh()
    guard lateFeed.error == nil, failures == [terminalError] else {
        throw APIError(message: "transport: late admission did not reconcile the durable run detail once")
    }
    print("smoke: late admission recovered the terminal error from HTTP run detail exactly once")

    func settle(_ ready: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while !ready(), Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        guard ready() else { throw APIError(message: "transport: timed out waiting for SSE reconciliation (\(feed.error ?? "no read error"))") }
    }
}
