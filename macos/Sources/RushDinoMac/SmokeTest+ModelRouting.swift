import Foundation
import RushDinoCore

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
            name: name, providerKind: .openai, defaultModel: "gpt-4.1-mini",
            baseURL: "http://127.0.0.1:\(port)/v1", apiKey: "sk-smoke"
        ))
        guard let id = profile["id"]?.stringValue else { throw APIError(message: "model routing: missing provider") }
        ids.append(id)
    }
    try await api.setBackgroundModel(nil)
    await store.loadProfiles()
    store.selectConversation(id: ConversationSelection.desktopDefaultID, navigate: false)
    try await waitForHandoff(store) { store.socket != nil && !store.historyLoading && !store.chatBusy && !store.isSending }
    let before = try await api.getJSON("/api/config")
    for (index, model) in ["gpt-4.1", "gpt-4.1-mini"].enumerated() {
        store.switchChatModel(profileID: ids[index], model: model)
        store.composerText = "MODEL_ROUTING_\(index)"
        store.sendMessage()
        try await waitForHandoff(store) {
            !store.isSending && store.messages.last(where: { $0.role == .assistant })?.content == "Selected \(model)"
        }
    }
    let after = try await api.getJSON("/api/config")
    let health = try await api.getJSON("/healthz")
    guard before == after, health["chat_ready"]?.boolValue == true,
          health["background_ready"]?.boolValue == false, mock.requests == 2 else {
        throw APIError(message: "model routing: chat changed shared configuration or required a background model")
    }
    try await smokeSetBackgroundModel(api, id: ids[0])
    await store.loadProfiles()
    guard store.chatModelChoice?.profileID == ids[1], store.chatModelChoice?.model == "gpt-4.1-mini" else {
        throw APIError(message: "model routing: background selection changed the chat model")
    }
    for id in ids { try await api.deleteProfile(id: id) }
    print("smoke: composer selected provider/model per run without changing shared defaults or background work")
    return .object(["requests": .number(Double(mock.requests)), "configurationUnchanged": .bool(before == after), "backgroundIndependent": .bool(true)])
}
