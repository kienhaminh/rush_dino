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
    await store.loadProfiles()
    store.switchChatModel(profileID: profileID, model: "gpt-6.1-terra")
    try await waitForHandoff(store) { !store.chatPreferencePending }
    let main = AppStore.defaultDesktopConversationID
    guard store.selectedConversationID == main else { throw APIError(message: "main chat: launch selected another session") }
    store.selectConversation(id: "background-smoke-profile-switch", navigate: false)
    store.selectConversation(id: main, navigate: false)
    try await waitForHandoff(store) { store.socket != nil && !store.historyLoading && !store.chatBusy && !store.isSending }
    try await store.socket?.ping()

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
    guard let mainSocket = store.socket else { throw APIError(message: "main chat: socket missing before background work") }
    store.composerText = "Keep this Main draft"
    store.selection = .workspace(.workflows)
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
          store.selection == .workspace(.workflows), store.selectedConversationID == main,
          store.messages == originalMessages, store.composerText == "Keep this Main draft",
          store.socket === mainSocket, !store.isSending,
          mainAfterGeneral.messages == originalMain.messages else {
        throw APIError(message: "main chat: general action state=\(generalFinished["state"]?.stringValue ?? "missing"), selection=\(String(describing: store.selection)), conversation=\(store.selectedConversationID), messagesSame=\(store.messages == originalMessages), draft=\(store.composerText), socketSame=\(store.socket === mainSocket), sending=\(store.isSending), historySame=\(mainAfterGeneral.messages == originalMain.messages)")
    }
    let conversationList = try await api.getConversations()
    guard let generalSummary = conversationList.items.first(where: { $0.id == generalSession }),
          generalSummary.kind == "user", generalSummary.source == "background", generalSummary.projectID == nil else {
        throw APIError(message: "main chat: general action session was not a background user conversation")
    }
    guard generalHistory.messages.contains(where: { $0.role == .user && $0.content == generalPrompt }),
          generalHistory.messages.filter({ $0.role == .assistant && $0.content.contains(generalOutput) }).count == 1 else {
        throw APIError(message: "main chat: background session did not retain the action and its result")
    }

    let project = try await api.createProject(CreateProjectRequest(name: "Background Project"))
    guard project.pmAgentId == nil, project.pmSessionId == nil else {
        throw APIError(message: "main chat: Project has a permanent PM assignment")
    }
    await store.loadProjects()
    await store.reloadConversations()
    store.openProject(project.id)
    try await waitForHandoff(store) { store.projectDetail?.id == project.id && !store.projectDetailLoading }
    store.agentChatVisible = false
    let projectPrompt = "Generate Specs with the spec-bootstrap skill."
    guard let projectRun = await store.startProjectAction(project, prompt: projectPrompt, title: "Generate Project Specs"),
          let projectSession = projectRun.sourceConversationID else {
        throw APIError(message: "main chat: Project background action was not accepted")
    }
    let projectFinished = try await api.getJSON("/api/runs/\(APIClient.pathSegment(projectRun.id))/wait?timeoutMs=30000&requireTerminal=true")
    guard let projectOutput = projectFinished["outputText"]?.stringValue else {
        throw APIError(message: "main chat: Project background action has no output: \(projectFinished)")
    }
    let projectHistory = try await waitForBackgroundOutput(api, conversationID: projectSession, output: projectOutput)
    let specs = try await api.getSpecs(projectID: project.id)
    let mainAfterProject = try await api.getConversation(main)
    let projectSessionSummary = try await api.getConversations().items.first { $0.id == projectSession }
    guard projectFinished["state"]?.stringValue == "completed",
          projectRun.conversationId != main,
          specs.contains(where: { $0.slug == "main-handoff" }),
          let projectSessionSummary, projectSessionSummary.source == "background",
          projectSessionSummary.projectID == project.id,
          projectHistory.messages.filter({ $0.role == .assistant && $0.content.contains(projectOutput) }).count == 1,
          store.selection == .project(project.id), store.selectedConversationID == main,
          store.messages == originalMessages, store.composerText == "Keep this Main draft",
          store.socket === mainSocket, !store.isSending,
          mainAfterProject.messages == originalMain.messages else {
        throw APIError(message: "main chat: Project action leaked into Main or failed (run=\(projectFinished), specs=\(specs.count), error=\(store.error ?? "none"))")
    }
    try captureHandoff(store, name: "background-project-action")
    await store.refreshBackgroundRuns()
    guard let displayedRun = store.backgroundRuns.first(where: { $0.id == projectRun.id }),
          displayedRun.state == "completed" else {
        throw APIError(message: "main chat: completed action is missing from background work list")
    }
    store.openBackgroundRun(displayedRun)
    try captureBackgroundWorkSheet(store, name: "background-project-action")
    store.showingBackgroundWork = false
    store.selectedBackgroundRunID = nil

    store.composerText = "Keep this Main draft"
    for page in [Destination.workflows, .machine, .agents] {
      store.loadDestination(page)
      store.openMainChat()
      guard store.selectedConversationID == main, store.composerText == "Keep this Main draft",
              store.messages.contains(where: { $0.role == .user && $0.content == typedMain }) else {
        throw APIError(message: "main chat: navigation lost Main history or its draft")
      }
    }
    store.loadDestination(.workflows)
    let mainMessages = store.messages
    store.openSourceConversation(main)
    guard store.sourceConversation?.id == main, store.selectedConversationID == main,
          store.selection == .workspace(.workflows), store.messages == mainMessages,
          store.composerText == "Keep this Main draft", store.socket === mainSocket else {
        throw APIError(message: "main chat: inspecting a source replaced Main's session, draft or socket")
    }
    store.sourceConversation = nil
    store.editInComposer("MANUAL_TYPED_PROJECT_CHAT_SMOKE", projectID: project.id)
    store.sendMessage()
    try await waitForHandoff(store) { !store.isSending }
    let typedProjectHistory = try await api.getConversation(main)
    guard typedProjectHistory.messages.contains(where: { $0.role == .user && $0.content == "MANUAL_TYPED_PROJECT_CHAT_SMOKE" && $0.projectId == project.id }),
          try await api.getProject(project.id).project.pmAgentId == nil else {
        throw APIError(message: "main chat: manually typed Project request lost Main routing")
    }
    store.composerText = ""
    print("smoke: background actions kept Main state; typed Main and Project requests still route through Main")
    let evidence = JSONValue.object([
        "mainConversationId": .string(main), "manualMainRequestPersisted": .bool(true),
        "generalBackgroundActionIsolated": .bool(true), "projectBackgroundActionCreatedSpec": .bool(true),
        "backgroundActionPreservedMainState": .bool(true), "manualProjectRequestRetainsRouting": .bool(true),
        "generalRunId": .string(generalRun.id), "generalSessionId": .string(generalSession),
        "generalOutput": .string(generalOutput), "projectRunId": .string(projectRun.id),
        "projectSessionId": .string(projectSession), "projectOutput": .string(projectOutput),
        "projectId": .string(project.id),
    ])
    try writeChatHandoffEvidence(evidence)
    return evidence
}

private func mainChatReply(_ request: JSONValue) -> String {
    let messages = request["messages"]?.arrayValue ?? []
    let last = messages.last
    let hasTools = !(request["tools"]?.arrayValue ?? []).isEmpty
    var delta: JSONValue
    if hasTools, last?["role"]?.stringValue == "user",
       last?["content"]?.stringValue?.contains("Generate Specs") == true {
        let projectID = (last?["content"]?.stringValue ?? "").components(separatedBy: "rushdino://projects/")
            .last?.prefix(while: { $0.isLetter || $0.isNumber || $0 == "_" }) ?? ""
        let content = "## Goal\nKeep one operator Main chat.\n## Scope\nProject handoffs.\n## Acceptance criteria\nAC-1: The background session receives the result.\n## Open questions\nNone.\n"
        delta = smokeToolCall("bash", arguments: .object([
            "command": .string("printf '%s' '\(content)' > main-handoff.md && rushdino project spec draft --project \(projectID) main-handoff --title 'Main handoff' --file main-handoff.md --json"),
        ]))
    } else {
        let text = !hasTools ? #"{"triples": []}"# : last?["role"]?.stringValue == "tool" ? "Spec draft created." : "Request received by the selected session."
        delta = .object(["choices": .array([.object([
            "index": .number(0), "delta": .object(["content": .string(text)]), "finish_reason": .string("stop"),
        ])])])
    }
    let encoded = String(decoding: try! JSONEncoder().encode(delta), as: UTF8.self)
    return SmokeMockProvider.events(delta: encoded, prompt: 100, completion: 8)
}

private func smokeToolCall(_ name: String, arguments: JSONValue) -> JSONValue {
    let encoded = String(decoding: try! JSONEncoder().encode(arguments), as: UTF8.self)
    return .object(["choices": .array([.object([
        "index": .number(0), "finish_reason": .string("tool_calls"), "delta": .object([
            "tool_calls": .array([.object([
                "index": .number(0), "id": .string("call_\(UUID().uuidString)"), "type": .string("function"),
                "function": .object(["name": .string(name), "arguments": .string(encoded)]),
            ])]),
        ]),
    ])])])
}

@MainActor
private func captureHandoff(_ store: AppStore, name: String) throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_PAGES_ARTIFACT_DIR"] else { return }
    let directory = URL(fileURLWithPath: path, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try snapshot(RootView(store: store).environment(\.colorScheme, .dark), appearance: .darkAqua,
                 size: NSSize(width: 1180, height: 720), to: directory.appendingPathComponent("chat-handoff-\(name).png"))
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
