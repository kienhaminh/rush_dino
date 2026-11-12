import AppKit
import RushDinoCore
import SwiftUI

/// The agent asks a question through `request_user_input`; the chat shows it as a card, the answer
/// reaches the waiting run, and the run goes on with it. Covers a picked option, "Other…" and Skip.
@MainActor
func questionRoundTrip(_ store: AppStore, api: APIClient) async throws {
    let mock = try SmokeMockProvider { questionReply($0) }
    let port = try await mock.start()
    defer { mock.stop() }
    let profile = try await api.createProfile(ProfileDraft(
        name: "Question smoke", providerKind: .openai, defaultModel: "gpt-6.1-terra",
        baseURL: "http://127.0.0.1:\(port)/v1", apiKey: "sk-smoke"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "question: missing profile") }
    await store.loadProfiles()
    store.switchChatModel(profileID: profileID, model: "gpt-6.1-terra")
    try await waitForHandoff(store) { !store.chatPreferencePending }
    store.selection = .workspace(.chat)
    store.agentChatVisible = false
    store.selectConversation(id: ConversationSelection.desktopDefaultID, navigate: false)
    try await waitForHandoff(store) { store.socket != nil && !store.historyLoading && !store.chatBusy && !store.isSending }
    try await store.socket?.ping()

    func ask() async throws -> (InputRequest, InputFieldSpec) {
        store.composerText = "ASK_QUESTION_SMOKE"
        store.sendMessage()
        try await settle("question") { store.waitingQuestions.contains { $0.spec.choiceField != nil } }
        guard let request = store.waitingQuestions.first(where: { $0.spec.choiceField != nil }),
              let field = request.spec.choiceField else { throw APIError(message: "question: no question reached the chat") }
        return (request, field)
    }
    func lastReply() -> String { store.messages.last { $0.role == .assistant }?.content ?? "" }
    func settle(_ what: String, until ready: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(45)
        while !ready(), Date() < deadline { try await Task.sleep(for: .milliseconds(20)) }
        guard ready() else {
            let server = (try? await api.getConversation(ConversationSelection.desktopDefaultID))?.messages.suffix(6)
                .map { "\($0.role.rawValue): \($0.content.prefix(60))" } ?? []
            let tail = store.messages.suffix(5).map { "\($0.role.rawValue): \($0.content.prefix(70))" } + ["server:"] + server
            throw APIError(message: "question: \(what) timed out (sending=\(store.isSending), busy=\(store.chatBusy), run=\(store.localRunId ?? "none"), pending=\(store.waitingQuestions.count), error=\(store.error ?? "none"), \(tail))")
        }
    }

    let (picked, pickedField) = try await ask()
    guard picked.spec.title == "Which check should I run first?", pickedField.options.map(\.label) == ["Appearance review", "Recovery steps", "Migration note"] else {
        throw APIError(message: "question: the card did not carry the agent's question and options")
    }
    try captureQuestion(store, name: "pending")
    let choice = QuestionCard.answer(for: pickedField, picked: ["recovery"], other: nil)
    store.resolveInputRequest(picked, values: [pickedField.name: choice.value], answer: choice.summary)
    try await settle("picked option") { !store.isSending && lastReply().contains("Noted") }
    guard lastReply().contains("recovery"), store.waitingQuestions.isEmpty,
          store.answeredQuestions.last?.answer == "Recovery steps", store.answeredQuestions.last?.skipped == false else {
        throw APIError(message: "question: the picked option did not reach the run (reply: \(lastReply()))")
    }
    try captureQuestion(store, name: "answered")

    let (typed, typedField) = try await ask()
    let other = QuestionCard.answer(for: typedField, picked: [], other: "Check the docs first")
    store.resolveInputRequest(typed, values: [typedField.name: other.value], answer: other.summary)
    try await settle("typed answer") { !store.isSending && lastReply().contains("Check the docs first") }
    guard store.answeredQuestions.last?.answer == "Check the docs first" else {
        throw APIError(message: "question: the typed answer did not reach the run (reply: \(lastReply()))")
    }

    let (skipped, _) = try await ask()
    store.resolveInputRequest(skipped, values: nil)
    try await settle("skip") { !store.isSending && lastReply().contains("cancelled") }
    guard store.answeredQuestions.last?.skipped == true, store.waitingQuestions.isEmpty else {
        throw APIError(message: "question: skipping did not end the wait (reply: \(lastReply()))")
    }
    store.composerText = ""
    print("smoke: agent question answered by option, by typing and skipped; the run went on each time")
}

private func questionReply(_ request: JSONValue) -> String {
    let messages = request["messages"]?.arrayValue ?? []
    let last = messages.last
    let hasTools = !(request["tools"]?.arrayValue ?? []).isEmpty
    let delta: JSONValue
    if hasTools, last?["role"]?.stringValue == "user", last?["content"]?.stringValue?.contains("ASK_QUESTION_SMOKE") == true {
        delta = questionToolCall(.object([
            "kind": .string("question"), "prompt": .string("Which check should I run first?"), "type": .string("select"),
            "required": .bool(true),
            "choices": .array([
                .object(["label": .string("Appearance review"), "value": .string("appearance")]),
                .object(["label": .string("Recovery steps"), "value": .string("recovery")]),
                .object(["label": .string("Migration note"), "value": .string("migration")]),
            ]),
        ]))
    } else {
        let text = !hasTools ? #"{"triples": []}"#
            : last?["role"]?.stringValue == "tool" ? "Noted: \(last?["content"]?.stringValue ?? "")" : "Request received."
        delta = .object(["choices": .array([.object([
            "index": .number(0), "delta": .object(["content": .string(text)]), "finish_reason": .string("stop"),
        ])])])
    }
    let encoded = String(decoding: try! JSONEncoder().encode(delta), as: UTF8.self)
    return SmokeMockProvider.events(delta: encoded, prompt: 100, completion: 8)
}

private func questionToolCall(_ arguments: JSONValue) -> JSONValue {
    let encoded = String(decoding: try! JSONEncoder().encode(arguments), as: UTF8.self)
    return .object(["choices": .array([.object([
        "index": .number(0), "finish_reason": .string("tool_calls"), "delta": .object([
            "tool_calls": .array([.object([
                "index": .number(0), "id": .string("call_\(UUID().uuidString)"), "type": .string("function"),
                "function": .object(["name": .string("request_user_input"), "arguments": .string(encoded)]),
            ])]),
        ]),
    ])])])
}

@MainActor
private func captureQuestion(_ store: AppStore, name: String) throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let directory = URL(fileURLWithPath: path, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try snapshot(RootView(store: store).environment(\.colorScheme, .light), appearance: .aqua,
                 size: NSSize(width: 1180, height: 720), to: directory.appendingPathComponent("question-e2e-\(name).png"))
}
