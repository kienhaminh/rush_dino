import Foundation
import RushDinoCore
import SwiftUI

/// Read-only history from one Telegram conversation. Replies are sent by the bot.
struct TelegramConversationView: View {
    @Bindable var store: AppStore
    let conversationID: String
    @State private var messages: [ChatMessage] = []
    @State private var loadError: String?
    @State private var loading = true
    @State private var historyRequestID = UUID()
    @Environment(\.workspaceContentWidth) private var contentWidth
    private var narrow: Bool { contentWidth < 580 }

    private var conversation: ConversationSummary? {
        store.conversations.first { $0.id == conversationID }
    }

    var body: some View {
        PagePanel {
            (narrow ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10)) : AnyLayout(HStackLayout(spacing: 10))) {
                HStack(spacing: 10) {
                    AppIcon(.telegram)
                        .foregroundStyle(Theme.accent)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(conversation?.displayTitle ?? "Telegram")
                            .font(.system(size: Theme.body, weight: .semibold))
                            .lineLimit(1)
                        Meta(text: "Telegram · read-only history")
                    }
                }
                HStack(spacing: 10) {
                    Spacer(minLength: 0)
                    Button {
                        store.openTelegramChannel()
                    } label: {
                        Label("Manage connection", icon: .settings)
                    }
                    .controlSize(.small)
                    if store.decisionCount > 0 {
                        Label("\(store.decisionCount) pending", icon: .hand)
                            .font(.system(size: Theme.micro, weight: .medium))
                            .foregroundStyle(Theme.attentionFill)
                    }
                }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 14)

            Rectangle().fill(Theme.border).frame(height: 1)

        } content: {
            if let loadError, messages.isEmpty {
                ContentUnavailableView {
                    Label { Text("Telegram history unavailable") } icon: { AppIcon(.warning, size: 40) }
                } description: {
                    Text(loadError)
                } actions: {
                    Button("Retry") { Task { await reload() } }
                        .buttonStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if loading && messages.isEmpty {
                DinoLoader(label: "Loading conversation…")
            } else if messages.isEmpty {
                AppUnavailableView(
                    "No Telegram messages",
                    icon: .chat,
                    description: Text("Messages from this conversation will appear here. Replies are sent by your Telegram bot.")
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                VStack(spacing: 0) {
                    if loadError != nil {
                        HStack(spacing: 8) {
                            AppIcon(.warning)
                                .foregroundStyle(Theme.attentionFill)
                            Text("History refresh failed. Showing the last loaded messages.")
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textMuted)
                            Spacer()
                            Button("Retry") { Task { await reload() } }
                                .controlSize(.small)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 8)
                        .background(Theme.attentionSurface)
                    }
                    transcript
                }
            }
        }
        .task(id: conversationID) {
            await reload()
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
                await reload()
            }
        }
        .enableHotReload()
    }

    private var transcript: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 28) {
                ForEach(ChatTranscript.turns(messages)) { turn in
                    switch turn {
                    case .user(let message):
                        if let group = Self.groupPresentation(message) {
                            VStack(alignment: .trailing, spacing: 6) {
                                if let reply = group.replyMessageID {
                                    Meta(text: "Reply to message #\(reply)")
                                }
                                UserTurn(message: group.message, speaker: group.speaker)
                            }
                            .help("Telegram user ID \(group.senderID)")
                        } else {
                            UserTurn(message: message)
                        }
                    case .agent(let agent):
                        AgentTurnView(turn: agent, streamingSince: nil)
                    }
                }
            }
            .frame(maxWidth: Theme.column)
            .padding(.horizontal, 40)
            .padding(.vertical, 28)
            .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.automatic)
        .overlay(alignment: .bottom) {
            Text("Replies are sent through Telegram.")
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(Theme.surface, in: Capsule())
                .padding(.bottom, 10)
                .allowsHitTesting(false)
        }
    }

    struct GroupPresentation {
        let message: ChatMessage
        let speaker: String
        let senderID: Int64
        let replyMessageID: Int64?
    }

    static func groupPresentation(_ message: ChatMessage) -> GroupPresentation? {
        guard message.role == .user,
              let payload = try? JSONDecoder().decode(JSONValue.self, from: Data(message.content.utf8)),
              let type = payload["chat"]?["type"]?.stringValue,
              ["group", "supergroup"].contains(type),
              let chatNumber = payload["chat"]?["id"]?.doubleValue,
              let chatID = Int64(exactly: chatNumber), chatID < 0,
              let senderNumber = payload["sender"]?["id"]?.doubleValue,
              let senderID = Int64(exactly: senderNumber), senderID > 0,
              let text = payload["text"]?.stringValue else { return nil }
        let name = payload["sender"]?["name"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let username = payload["sender"]?["username"]?.stringValue
        let speaker = if let name, !name.isEmpty {
            name
        } else if let username, !username.isEmpty {
            "@\(username)"
        } else {
            "Telegram user \(senderID)"
        }
        var display = message
        display.content = text
        let reply = payload["reply_to"]?["message_id"]?.doubleValue.flatMap { Int64(exactly: $0) }
        return GroupPresentation(message: display, speaker: speaker, senderID: senderID, replyMessageID: reply)
    }

    @MainActor
    private func reload() async {
        let requestID = UUID()
        historyRequestID = requestID
        guard let api = store.api else {
            guard store.selection == .telegramConversation(conversationID) else { return }
            loading = false
            loadError = "The local server is not connected."
            return
        }
        do {
            let detail = try await api.getConversation(conversationID)
            guard !Task.isCancelled, historyRequestID == requestID,
                  store.selection == .telegramConversation(conversationID) else { return }
            messages = detail.messages
            loadError = nil
            loading = false
        } catch {
            guard !Task.isCancelled, historyRequestID == requestID,
                  store.selection == .telegramConversation(conversationID) else { return }
            loadError = "Could not load this conversation. Check the server connection and retry."
            loading = false
        }
    }
}
