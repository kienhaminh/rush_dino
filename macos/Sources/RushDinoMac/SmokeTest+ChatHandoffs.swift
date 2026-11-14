import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func chatHandoffsRoundTrip(_ store: AppStore, api: APIClient) async throws -> JSONValue {
    let mock = try SmokeMockProvider { mainChatReply($0) }
    let port = try await mock.start()
    defer { mock.stop() }
    let profile = try await api.createProfile(ProfileDraft(
        name: "Main chat smoke", providerKind: .openai, defaultModel: "gpt-6.1-terra",
        baseURL: "http://127.0.0.1:\(port)/v1", apiKey: "sk-smoke"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "main chat: missing profile") }
    try await api.setChatModelChoice(profileID: profileID, model: "gpt-6.1-terra")
    await store.loadProfiles()
    try await waitForHandoff(store) { store.canSendChat }
    let main = AppStore.defaultDesktopConversationID
    guard store.selectedConversationID == main else { throw APIError(message: "main chat: launch selected another session") }
    store.selectConversation(id: "background-smoke-profile-switch", navigate: false)
    store.selectConversation(id: main, navigate: false)
    try await waitForHandoff(store) { store.conversationFeed?.connected == true && !store.historyLoading && !store.chatBusy && !store.isSending }

    let typedMain = "MANUAL_MAIN_CHAT_SMOKE"
    store.composerText = typedMain
    store.sendMessage()
    try await waitForHandoff(store) {
        store.messages.contains { $0.role == .user && $0.content == typedMain } && !store.isSending
    }
    let originalMain = try await api.getConversation(main)
    store.adoptLatestTraceID(from: originalMain.messages)
    let originalMessages = store.messages
    guard originalMain.messages.contains(where: { $0.role == .user && $0.content == typedMain }) else {
        throw APIError(message: "main chat: manually typed request was not persisted")
    }
    guard let mainFeed = store.conversationFeed else { throw APIError(message: "main chat: feed missing before background work") }
    store.composerText = "Keep this Main draft"
    store.selection = .workspace(.skills)
    store.agentChatVisible = false
    let generalPrompt = "Review the local workspace in a background session."
    guard let generalRun = await store.startBackgroundAction(prompt: generalPrompt, title: "Machine review", kind: .machineReview) else {
        throw APIError(message: "main chat: general background action was not accepted")
    }
    guard let generalSession = generalRun.sessionId else {
        throw APIError(message: "main chat: general action has no dedicated session")
    }
    let generalFinished = try await api.getJSON("/api/runs/\(APIClient.pathSegment(generalRun.id))/wait?timeoutMs=30000&requireTerminal=true")
    guard let generalOutput = generalFinished["outputText"]?.stringValue else {
        throw APIError(message: "main chat: general background action has no output")
    }
    let generalHistory = try await waitForBackgroundOutput(api, conversationID: generalSession, output: generalOutput)
    let mainAfterGeneral = try await api.getConversation(main)
    guard generalFinished["state"]?.stringValue == "completed",
          generalRun.conversationId == generalSession,
          store.selection == .workspace(.skills), store.selectedConversationID == main,
          store.messages == originalMessages, store.composerText == "Keep this Main draft",
          store.conversationFeed === mainFeed, !store.isSending,
          mainAfterGeneral.messages == originalMain.messages else {
        throw APIError(message: "main chat: general action state=\(generalFinished["state"]?.stringValue ?? "missing"), selection=\(String(describing: store.selection)), conversation=\(store.selectedConversationID), messagesSame=\(store.messages == originalMessages), draft=\(store.composerText), feedSame=\(store.conversationFeed === mainFeed), sending=\(store.isSending), historySame=\(mainAfterGeneral.messages == originalMain.messages)")
    }
    let conversationList = try await api.getConversations()
    guard let generalSummary = conversationList.items.first(where: { $0.id == generalSession }),
          generalSummary.kind == "user", generalSummary.source == "background" else {
        throw APIError(message: "main chat: general action session was not a background user conversation")
    }
    guard generalHistory.messages.contains(where: { $0.role == .user && $0.content == generalPrompt }),
          generalHistory.messages.filter({ $0.role == .assistant && $0.content.contains(generalOutput) }).count == 1 else {
        throw APIError(message: "main chat: background session did not retain the action and its result")
    }

    await store.reloadConversations()
    await store.refreshBackgroundRuns()
    guard let displayedRun = store.backgroundRuns.first(where: { $0.id == generalRun.id }),
          displayedRun.state == "completed" else {
        throw APIError(message: "main chat: completed action is missing from background work list")
    }
    store.openBackgroundRun(displayedRun)
    try captureBackgroundWorkSheet(store, name: "background-action")
    store.showingBackgroundWork = false
    store.selectedBackgroundRunID = nil

    store.composerText = "Keep this Main draft"
    for page in [Destination.skills, .machine, .agents] {
      store.loadDestination(page)
      store.openMainChat()
      guard store.selectedConversationID == main, store.composerText == "Keep this Main draft",
              store.messages.contains(where: { $0.role == .user && $0.content == typedMain }) else {
        throw APIError(message: "main chat: navigation lost Main history or its draft")
      }
    }
    store.loadDestination(.skills)
    let mainMessages = store.messages
    store.openSourceConversation(main)
    guard store.sourceConversation?.id == main, store.selectedConversationID == main,
          store.selection == .workspace(.skills), store.messages == mainMessages,
          store.composerText == "Keep this Main draft", store.conversationFeed === mainFeed else {
        throw APIError(message: "main chat: inspecting a source replaced Main's session, draft or feed")
    }
    store.sourceConversation = nil
    store.composerText = ""
    print("smoke: background actions kept Main state; typed Main requests still route through Main")
    let evidence = JSONValue.object([
        "mainConversationId": .string(main), "manualMainRequestPersisted": .bool(true),
        "generalBackgroundActionIsolated": .bool(true),
        "backgroundActionPreservedMainState": .bool(true),
        "generalRunId": .string(generalRun.id), "generalSessionId": .string(generalSession),
        "generalOutput": .string(generalOutput),
    ])
    try writeChatHandoffEvidence(evidence)
    return evidence
}

private func mainChatReply(_ request: JSONValue) -> String {
    let delta = JSONValue.object(["choices": .array([.object([
        "index": .number(0), "delta": .object(["content": .string("Request received by the selected session.")]),
        "finish_reason": .string("stop"),
    ])])])
    let encoded = String(decoding: try! JSONEncoder().encode(delta), as: UTF8.self)
    return SmokeMockProvider.events(delta: encoded, prompt: 100, completion: 8)
}

@MainActor
private func captureBackgroundWorkSheet(_ store: AppStore, name: String) throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let directory = URL(fileURLWithPath: path, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try snapshot(BackgroundWorkSheet(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                 size: NSSize(width: 760, height: 590), to: directory.appendingPathComponent("background-work-\(name).png"))
}

@MainActor
private func writeChatHandoffEvidence(_ evidence: JSONValue) throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let directory = URL(fileURLWithPath: path, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    let data = try encoder.encode(evidence)
    try data.write(to: directory.appendingPathComponent("chat-handoff-background-actions.json"), options: .atomic)
}

private func waitForBackgroundOutput(
    _ api: APIClient,
    conversationID: String,
    output: String,
    line: Int = #line
) async throws -> ConversationDetail {
    let deadline = Date().addingTimeInterval(10)
    var history = try await api.getConversation(conversationID)
    while !history.messages.contains(where: { $0.role == .assistant && $0.content.contains(output) }), Date() < deadline {
        try await Task.sleep(for: .milliseconds(25))
        history = try await api.getConversation(conversationID)
    }
    guard history.messages.contains(where: { $0.role == .assistant && $0.content.contains(output) }) else {
        throw APIError(message: "main chat: background result was not published at line \(line)")
    }
    return history
}

@MainActor
func waitForHandoff(_ store: AppStore, line: Int = #line, until ready: () -> Bool) async throws {
    let deadline = Date().addingTimeInterval(10)
    while !ready(), Date() < deadline { try await Task.sleep(for: .milliseconds(10)) }
    guard ready() else { throw APIError(message: "main chat: timed out at line \(line) (\(store.error ?? "no error"), sending=\(store.isSending), run=\(store.localRunId ?? "none"), messages=\(store.messages.count))") }
}
