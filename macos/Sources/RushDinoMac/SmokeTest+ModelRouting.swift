import Foundation
import RushDinoCore

@MainActor
func renderModelChoiceArtifact(_ path: String) async throws {
    let store = AppStore()
    defer { store.shutdown() }
    await store.boot()
    guard store.booted, let api = store.api else {
        throw APIError(message: "model routing: boot failed: \(store.bootFailure ?? "not ready")")
    }
    let artifact = try await perRunModelsRoundTrip(store, api: api)
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    try encoder.encode(artifact).write(to: URL(fileURLWithPath: path))
    print("smoke: model choice artifact \(path)")
}

@MainActor
func perRunModelsRoundTrip(_ store: AppStore, api: APIClient) async throws -> JSONValue {
    let mock = try SmokeMockProvider { request in
        let model = request["model"]?.stringValue ?? "missing"
        let delta = #"{"choices":[{"index":0,"delta":{"content":"Selected \#(model)"},"finish_reason":"stop"}]}"#
        return SmokeMockProvider.events(delta: delta, prompt: 10, completion: 2)
    }
    let port = try await mock.start()
    defer { mock.stop() }
    var ids: [String] = []
    for name in ["Chat routing A", "Chat routing B"] {
        let profile = try await api.createProfile(ProfileDraft(
            name: name, providerKind: .openai, defaultModel: "gpt-6.1-terra",
            baseURL: "http://127.0.0.1:\(port)/v1", apiKey: "sk-smoke"
        ))
        guard let id = profile["id"]?.stringValue else { throw APIError(message: "model routing: missing provider") }
        ids.append(id)
    }
    await store.loadProfiles()
    store.selectConversation(id: ConversationSelection.desktopDefaultID, navigate: false)
    try await waitForHandoff(store) { store.socket != nil && !store.historyLoading && !store.chatBusy && !store.isSending }
    let before = try await api.getJSON("/api/config")
    for (index, model) in ["gpt-6.1-sol", "gpt-6.1-terra"].enumerated() {
        store.switchChatModel(profileID: ids[index], model: model)
        try await waitForHandoff(store) { !store.chatPreferencePending && store.canSendChat }
        store.composerText = "MODEL_ROUTING_\(index)"
        store.sendMessage()
        try await waitForHandoff(store) {
            !store.isSending && store.messages.last(where: { $0.role == .assistant })?.content == "Selected \(model)"
        }
    }
    let after = try await api.getJSON("/api/config")
    let health = try await api.getJSON("/healthz")
    func withoutChatPreference(_ value: JSONValue) -> JSONValue {
        var object = value.objectValue ?? [:]
        object.removeValue(forKey: "chat_model_choice")
        var agent = object["agent"]?.objectValue ?? [:]
        agent.removeValue(forKey: "model_selection")
        agent.removeValue(forKey: "effective_model_selection")
        object["agent"] = .object(agent)
        return .object(object)
    }
    guard withoutChatPreference(before) == withoutChatPreference(after),
          after["chat_model_choice"]?["profile_id"]?.stringValue == ids[1],
          after["chat_model_choice"]?["model"]?.stringValue == "gpt-6.1-terra",
          after["agent"]?["model_selection"]?.stringValue == "manual",
          health["chat_ready"]?.boolValue == true, mock.requests == 2 else {
        throw APIError(message: "model routing: choice was not saved or unrelated settings changed")
    }
    store.chatModelChoice = nil
    store.chatModelChoiceWasPicked = false
    await store.loadProfiles()
    guard store.chatModelChoice == ProviderModelChoice(profileID: ids[1], model: "gpt-6.1-terra") else {
        throw APIError(message: "model routing: server choice was not restored")
    }
    try await api.setChatModelChoice(profileID: ids[0], model: "gpt-6.1-sol")
    await store.loadProfiles()
    guard store.chatModelChoice == ProviderModelChoice(profileID: ids[0], model: "gpt-6.1-sol") else {
        throw APIError(message: "model routing: shared server choice was not loaded")
    }
    for id in ids { try await api.deleteProfile(id: id) }
    let deleted = try await api.getJSON("/api/config")
    guard deleted["chat_model_choice"] == .null else {
        throw APIError(message: "model routing: deleted profile left a stale saved choice")
    }
    print("smoke: composer saved and restored the shared model choice without changing provider defaults")
    return .object(["requests": .number(Double(mock.requests)), "serverChoiceRestored": .bool(true), "providerDefaultsUnchanged": .bool(before["profiles"] == after["profiles"])])
}
