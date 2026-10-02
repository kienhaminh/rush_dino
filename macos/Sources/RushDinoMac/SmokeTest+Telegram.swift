import Foundation
import RushDinoCore

/// Checks Telegram settings/status contracts and the desktop/channel selection boundary.
func telegramRoundTrip(_ api: APIClient) async throws {
    let decisions = try await api.getJSON("/api/approvals")
    guard decisions["inputs"]?.arrayValue != nil else {
        throw APIError(message: "telegram: Decisions input queue is missing")
    }
    let ids: [Int64] = [123_456_789, 987_654_321]
    let groupIDs: [Int64] = [-1_001_234_567_890, -1_009_876_543_210]
    try await api.updateTelegramConfiguration(
        enabled: false,
        allowedUserIDs: ids,
        allowedGroupIDs: groupIDs,
        groupResponseMode: "mentions_only",
        groupCooldownSecs: 120
    )
    let config = try await api.getJSON("/api/config")
    let savedIDs = config["telegram"]?["allowed_user_ids"]?.arrayValue?.compactMap { $0.intValue } ?? []
    let savedGroupIDs = config["telegram"]?["allowed_group_ids"]?.arrayValue?.compactMap { value -> Int64? in
        guard let number = value.doubleValue else { return nil }
        return Int64(exactly: number)
    } ?? []
    guard config["telegram"]?["enabled"]?.boolValue == false,
          savedIDs == ids.map(Int.init),
          savedGroupIDs == groupIDs,
          config["telegram"]?["group_response_mode"]?.stringValue == "mentions_only",
          config["telegram"]?["group_cooldown_secs"]?.intValue == 120 else {
        throw APIError(message: "telegram: config patch did not preserve private and group settings")
    }

    let status = try await api.telegramStatus()
    guard !status.enabled, status.state == "disabled" else {
        throw APIError(message: "telegram: disabled bot returned status \(status.state)")
    }
    let pairing = try await api.telegramPairingStatus()
    guard pairing.state == "idle", pairing.pairedUsers.isEmpty else {
        throw APIError(message: "telegram: fresh pairing state is not idle")
    }
    try await api.cancelTelegramPairing()
    var missingTokenRejected = false
    do {
        _ = try await api.createTelegramPairing()
    } catch let error as APIError where error.statusCode == 400 {
        missingTokenRejected = true
    }
    guard missingTokenRejected else {
        throw APIError(message: "telegram: pairing accepted a missing bot token")
    }

    try await api.setCredential(.telegramBotToken, value: "123456789:telegram-smoke-secret-123")
    let credentials = try await api.credentials()
    guard credentials[CredentialKey.telegramBotToken.rawValue]?.stringValue == "***" else {
        throw APIError(message: "telegram: bot token was not masked in credentials response")
    }
    try await api.setCredential(.telegramBotToken, value: nil)
    let cleared = try await api.credentials()
    guard cleared[CredentialKey.telegramBotToken.rawValue] == .null else {
        throw APIError(message: "telegram: bot token clear did not persist")
    }

    try await telegramSelectionIsolation(api)
    print("smoke: Telegram group config, masked token, pairing API, status, channel isolation, and refreshed input decisions ok")
}

@MainActor
private func telegramSelectionIsolation(_ api: APIClient) async throws {
    let groupMessage = ChatMessage(role: .user, content: #"{"chat":{"id":-1001234567890,"type":"supergroup","thread_id":7},"sender":{"id":456789,"name":"Linh","username":"linh"},"reply_to":{"message_id":31},"text":"Let's ship tomorrow."}"#)
    guard let group = TelegramConversationView.groupPresentation(groupMessage),
          group.message.content == "Let's ship tomorrow.", group.message.id == groupMessage.id,
          group.speaker == "Linh", group.senderID == 456_789, group.replyMessageID == 31,
          TelegramConversationView.groupPresentation(ChatMessage(role: .user, content: "Private text")) == nil else {
        throw APIError(message: "telegram: group transcript lost speaker, reply or text presentation")
    }
    let store = AppStore()
    let desktopID = store.selectedConversationID
    let desktopMessages = [ChatMessage(role: .user, content: "desktop transcript")]
    let encodedConversations = Data(#"[{"id":"telegram-smoke","source":"telegram","kind":"user"},{"id":"desktop","title":"Desktop chat","source":"desktop","kind":"user"}]"#.utf8)
    store.conversations = try JSONDecoder().decode([ConversationSummary].self, from: encodedConversations)
    let desktopInput = try decodeInputRequest(id: "desktop-input", conversationID: "desktop")
    let telegramInput = try decodeInputRequest(id: "telegram-input", conversationID: "telegram-smoke")
    store.pendingInputRequests = [desktopInput]
    store.inputRequestQueue = [telegramInput, desktopInput]
    store.conversationActivityCount["telegram-smoke"] = 1
    store.booted = true
    store.messages = desktopMessages
    store.openTelegramChannel()
    guard store.selection == .telegramChannel,
          store.hasWorkspaceSelection,
          store.selectedConversationID == desktopID,
          store.messages == desktopMessages,
          store.conversationActivityCount["telegram-smoke"] == 1,
          store.pendingInputRequests == [desktopInput],
          store.inputRequestQueue.map(\.requestId) == ["telegram-input", "desktop-input"] else {
        throw APIError(message: "telegram: opening channel management changed chat history or pending decisions")
    }
    store.openSettings()
    guard store.selection == .settings, store.messages == desktopMessages else {
        throw APIError(message: "telegram: returning to Settings changed the desktop conversation")
    }
    store.openTelegramChannel()
    store.selectConversation(id: "telegram-smoke")
    guard store.selection == .telegramConversation("telegram-smoke"),
          store.selectedConversationID == desktopID,
          store.messages == desktopMessages,
          store.conversationActivityCount["telegram-smoke"] == nil,
          store.hasWorkspaceSelection,
          store.canStartNewChat,
          store.decisionSource("telegram-smoke") == "Telegram",
          store.decisionSource("desktop") == "This chat",
          store.decisionSource(nil) == "Unknown conversation",
          store.inputRequestQueue.map(\.requestId) == ["telegram-input", "desktop-input"],
          store.pendingInputRequests == [desktopInput],
          store.decisionInputRequests.map(\.requestId) == ["desktop-input", "telegram-input"],
          store.decisionCount == 2,
          store.decisionInputRequests.first(where: { $0.requestId == "telegram-input" })
            .map({ store.decisionSource($0.conversationId) }) == "Telegram" else {
        throw APIError(message: "telegram: selecting a channel changed desktop chat state or hid Decisions")
    }

    store.api = api
    await store.loadDecisions()
    guard store.pendingInputRequests.isEmpty,
          store.inputRequestQueue.isEmpty,
          store.decisionInputRequests.isEmpty,
          store.decisionCount == 0 else {
        throw APIError(message: "telegram: refreshing an empty server input queue did not clear stale decisions")
    }

    store.openTelegramChannel()
    await store.reloadSettings()
    guard store.selection == .telegramChannel,
          store.settings?.config?["telegram"]?["group_response_mode"]?.stringValue == "mentions_only",
          store.settings?.credentials?[CredentialKey.telegramBotToken.rawValue] == .null,
          store.messages == desktopMessages else {
        throw APIError(message: "telegram: channel screen could not load saved connection configuration")
    }
    if let artifact = ProcessInfo.processInfo.environment["RUSHDINO_SMOKE_ARTIFACT"] {
        let evidence = URL(fileURLWithPath: artifact).deletingLastPathComponent()
            .appendingPathComponent("smoke-telegram-channel.json")
        let data = try JSONEncoder().encode([
            "dedicated_channel_selection": true,
            "settings_navigation_preserved_chat": true,
            "channel_history_preserved_chat": true,
            "pending_decisions_preserved": true,
            "connection_configuration_loaded": true,
        ])
        try data.write(to: evidence)
    }
}

private func decodeInputRequest(id: String, conversationID: String) throws -> InputRequest {
    let data = Data("""
    {"request_id":"\(id)","conversation_id":"\(conversationID)","payload":{"spec":{"title":"Smoke question","fields":[]}}}
    """.utf8)
    return try JSONDecoder().decode(InputRequest.self, from: data)
}
