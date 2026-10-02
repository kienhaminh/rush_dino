import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func chatHandoffsRoundTrip(_ store: AppStore, api: APIClient) async throws -> JSONValue {
    let mock = try SmokeMockProvider { mainChatReply($0) }
    let port = try await mock.start()
    defer { mock.stop() }
    let profile = try await api.createProfile(ProfileDraft(
        name: "Main chat smoke", providerKind: .openai, defaultModel: "gpt-4.1-mini",
        baseURL: "http://127.0.0.1:\(port)/v1", apiKey: "sk-smoke"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "main chat: missing profile") }
    try await api.setDefaultProfile(id: profileID)
    await store.loadProfiles()
    let main = AppStore.defaultDesktopConversationID
    guard store.selectedConversationID == main else { throw APIError(message: "main chat: launch selected another session") }
    try await waitForHandoff(store) { store.socket != nil && !store.historyLoading }

    let navigationSocket = store.socket
    let selections: [Selection] = Destination.sections.map { .workspace($0) } + [.settings, .telegramChannel, .workspace(.chat)]
    var screens: [JSONValue] = []
    for (index, selection) in selections.enumerated() {
        store.selection = selection
        let prompt = selection == .workspace(.machine) ? AppStore.machineReviewPrompt : "Main chat request \(index)"
        store.askInMainChat(prompt)
        try await waitForHandoff(store) {
            store.messages.contains { $0.role == .user && $0.content == prompt } && !store.isSending
        }
        let history = try await api.getConversation(main)
        guard store.selection == selection, store.selectedConversationID == main,
              history.messages.filter({ $0.role == .user && $0.content == prompt }).count == 1,
              store.socket === navigationSocket,
              !store.hasWorkspaceSelection || (store.floatingChatExpanded && store.sidebarVisible) else {
            throw APIError(message: "main chat: request left \(selection) or its single Main session")
        }
        screens.append(.string("\(selection)"))
    }

    let project = try await api.createProject(CreateProjectRequest(name: "Main chat Project"))
    guard let pmID = project.pmAgentId else { throw APIError(message: "main chat: missing Project PM") }
    await store.loadProjects()
    await store.reloadConversations()
    store.openProject(project.id)
    try await waitForHandoff(store) { store.projectDetail?.id == project.id && !store.projectDetailLoading }
    try captureHandoff(store, name: "assigned-pm-setup")
    store.workspaceSidebarVisible = false
    await store.askMainAboutProject(project, prompt: "Generate Specs with the spec-bootstrap skill.")
    try await waitForHandoff(store) {
        store.messages.contains { $0.role == .assistant && $0.content.contains("rushdino://projects/\(project.id)") && $0.content.contains("Spec draft created.") } && !store.isSending
            && store.projectSpecs[project.id]?.contains(where: { $0.slug == "main-handoff" }) == true
    }
    let specs = try await api.getSpecs(projectID: project.id)
    let projectDetail = try await api.getProject(project.id)
    guard store.selection == .project(project.id), store.selectedConversationID == main,
          specs.contains(where: { $0.slug == "main-handoff" }),
          projectDetail.project.pmState == "ready", projectDetail.conversations.isEmpty,
          projectDetail.activity.allSatisfy({ $0.conversationId == main }),
          store.messages.last(where: { $0.role == .assistant })?.content.contains("Spec draft created.") == true else {
        throw APIError(message: "main chat: Specs delegation failed (selected=\(store.selectedConversationID), specs=\(specs.count), PM=\(pmID), state=\(projectDetail.project.pmState ?? "none"), error=\(store.error ?? "none"))")
    }
    let mainHistory = try await api.getConversation(main)
    let mainSummary = try await api.getConversations().items.first { $0.id == main }
    guard let mainSummary, mainSummary.projectID == nil,
          let projectRequest = mainHistory.messages.last(where: { $0.role == .user && $0.content.contains("Generate Specs") }),
          projectRequest.projectId == project.id else {
        throw APIError(message: "main chat: Project request was not persisted in the unbound Main session")
    }
    await store.reloadHistory()
    let initialResults = store.messages.filter { $0.content.contains("rushdino://projects/\(project.id)") && $0.content.contains("Spec draft created.") }.count
    store.sendMessage(projectRequest.content, projectID: projectRequest.projectId)
    try await waitForHandoff(store) {
        store.messages.filter { $0.content.contains("rushdino://projects/\(project.id)") && $0.content.contains("Spec draft created.") }.count > initialResults && !store.isSending
    }
    store.editInComposer(projectRequest.content, projectID: projectRequest.projectId)
    store.composerText += " Include the edited acceptance criteria."
    store.sendMessage()
    try await waitForHandoff(store) {
        store.messages.filter { $0.content.contains("rushdino://projects/\(project.id)") && $0.content.contains("Spec draft created.") }.count > initialResults + 1 && !store.isSending
    }
    let retriedHistory = try await api.getConversation(main)
    guard retriedHistory.messages.filter({ $0.role == .user && $0.content.contains("Generate Specs") && $0.projectId == project.id }).count == 3 else {
        throw APIError(message: "main chat: retry or edited request lost its Project routing")
    }
    try captureHandoff(store, name: "single-main-project")

    store.composerText = "Keep this Main draft"
    for page in [Destination.plans, .machine, .agents] {
        store.loadDestination(page)
        store.openMainChat()
        guard store.selectedConversationID == main, store.composerText == "Keep this Main draft",
              store.messages.contains(where: { $0.role == .user && $0.content.contains("Generate Specs") }) else {
            throw APIError(message: "main chat: navigation lost Main history or its draft")
        }
    }
    store.loadDestination(.plans)
    let mainMessages = store.messages
    let mainSocket = store.socket
    store.openSourceConversation(main)
    guard store.sourceConversation?.id == main, store.selectedConversationID == main,
          store.selection == .workspace(.plans), store.messages == mainMessages,
          store.composerText == "Keep this Main draft", store.socket === mainSocket else {
        throw APIError(message: "main chat: inspecting a source replaced Main's session, draft or socket")
    }
    store.sourceConversation = nil
    store.sendMessage()
    try await waitForHandoff(store) { !store.isSending }
    guard try await api.getConversation(main).messages.contains(where: { $0.content == "Keep this Main draft" }),
          try await api.getProject(project.id).project.pmAgentId == pmID else {
        throw APIError(message: "main chat: sending after source inspection wrote to the source conversation")
    }
    _ = try await api.refreshEpoch(conversationID: main)
    let beforeCreation = try await api.getConversation(main)
    store.workspaceSidebarVisible = false
    store.composerText = "Keep this Project creation draft"
    guard let freshProject = await store.createProject(name: "Another Main Project", description: nil, path: nil) else {
        throw APIError(message: "main chat: Project creation failed")
    }
    try await waitForHandoff(store) { store.projectDetail?.id == freshProject.id && !store.projectDetailLoading }
    let afterCreation = try await api.getConversation(main)
    guard afterCreation.messages == beforeCreation.messages,
          freshProject.pmAgentId != nil, freshProject.pmState == "pending",
          afterCreation.epochId == beforeCreation.epochId, afterCreation.pendingChanges == false,
          store.composerText == "Keep this Project creation draft", store.workspaceSidebarVisible, !store.isSending else {
        throw APIError(message: "main chat: Project creation changed Main's transcript, draft, or prompt epoch")
    }
    store.composerText = ""
    await store.loadProjectDetail(project.id)
    guard store.selectedProjectID == freshProject.id, store.projectDetail?.id == freshProject.id else {
        throw APIError(message: "main chat: a delayed Project refresh replaced the current Project")
    }
    await store.askMainAboutProject(freshProject, prompt: "Generate Specs with the spec-bootstrap skill.")
    try await waitForHandoff(store) {
        store.messages.contains { $0.role == .assistant && $0.content.contains("rushdino://projects/\(freshProject.id)") && $0.content.contains("Spec draft created.") } && !store.isSending
    }
    guard store.selectedConversationID == main, store.selection == .project(freshProject.id),
          try await api.getSpecs(projectID: freshProject.id).contains(where: { $0.slug == "main-handoff" }),
          try await api.getProject(freshProject.id).conversations.isEmpty,
          try await api.getProject(project.id).conversations.isEmpty, freshProject.pmAgentId != pmID else {
        throw APIError(message: "main chat: first Project request switched the operator session or duplicated the PM conversation")
    }
    store.chatBusy = true
    store.askInMainChat("Retain this draft while busy")
    try await Task.sleep(for: .milliseconds(120))
    store.composerText = "Edited draft"
    store.chatBusy = false
    try await Task.sleep(for: .milliseconds(120))
    guard store.composerText == "Edited draft", !store.isSending else {
        throw APIError(message: "main chat: delayed request sent over an edited draft")
    }
    print("smoke: one Main session on \(screens.count) screens; PM creates scoped Specs and returns results to Main")
    return .object([
        "mainConversationId": .string(main), "screens": .array(screens), "singleMainSession": .bool(true),
        "projectSpecCreated": .bool(true), "firstProjectSpecCreated": .bool(true), "draftAndHistoryRetained": .bool(true),
        "sourceInspectionKeepsMain": .bool(true),
        "retryAndEditRetainProject": .bool(true),
        "projectCreationKeepsMain": .bool(true),
        "staleProjectRefreshIgnored": .bool(true),
    ])
}

private func mainChatReply(_ request: JSONValue) -> String {
    let messages = request["messages"]?.arrayValue ?? []
    let last = messages.last
    let hasTools = !(request["tools"]?.arrayValue ?? []).isEmpty
    var delta: JSONValue
    if hasTools, last?["role"]?.stringValue == "user",
       last?["content"]?.stringValue?.contains("Generate Specs") == true {
        delta = smokeToolCall("spec", arguments: .object([
            "action": .string("draft"), "slug": .string("main-handoff"), "title": .string("Main handoff"),
            "content": .string("## Goal\nKeep one operator Main chat.\n## Scope\nProject handoffs.\n## Acceptance criteria\nAC-1: Main receives the result.\n## Open questions\nNone.\n"),
        ]))
    } else {
        let text = !hasTools ? #"{"triples": []}"# : last?["role"]?.stringValue == "tool" ? "Spec draft created." : "Request received in main chat."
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
func waitForHandoff(_ store: AppStore, line: Int = #line, until ready: () -> Bool) async throws {
    let deadline = Date().addingTimeInterval(10)
    while !ready(), Date() < deadline { try await Task.sleep(for: .milliseconds(10)) }
    guard ready() else { throw APIError(message: "main chat: timed out at line \(line) (\(store.chatFailure?.message ?? store.error ?? "no error"), sending=\(store.isSending), run=\(store.localRunId ?? "none"), messages=\(store.messages.count))") }
}
