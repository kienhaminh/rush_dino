import Foundation
import RushDinoCore
import SwiftUI

/// Read-only history from one Telegram conversation. Replies are sent by the bot.
struct TelegramConversationView: View {
    @Bindable var store: AppStore
    let conversationID: String
    @Environment(\.telegramConversationFixture) private var fixture
    @State private var messages: [ChatMessage] = []
    @State private var loadError: String?
    @State private var loading = true
    @State private var historyRequestID = UUID()

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Text("Telegram · read-only history")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                Spacer()
                Button {
                    store.openTelegramChannel()
                } label: {
                    Label("Manage connection", systemImage: "gearshape")
                }
                .buttonStyle(.settings(.link))
            }
            .padding(.leading, 24)
            .padding(.trailing, 16)
            .frame(height: 32)

            if let loadError, messages.isEmpty {
                ContentUnavailableView {
                    Label("Telegram history unavailable", systemImage: "exclamationmark.triangle")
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
                ContentUnavailableView(
                    "No Telegram messages",
                    systemImage: "bubble.left.and.bubble.right",
                    description: Text("Messages from this conversation will appear here. Replies are sent by your Telegram bot.")
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                VStack(spacing: 0) {
                    if loadError != nil {
                        HStack(spacing: 8) {
                            Image(systemName: "exclamationmark.triangle.fill")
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
        .onAppear {
            if let fixture {
                messages = fixture
                loading = false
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
            LazyVStack(alignment: .leading, spacing: 10) {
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
                        AgentTurnView(
                            turn: agent, streamingSince: nil,
                            feedback: store.replyFeedback(conversationID: conversationID, turn: agent)
                        )
                    }
                }
            }
            .frame(maxWidth: Theme.column)
            .padding(.horizontal, 40)
            .padding(.vertical, 28)
            .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.automatic)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            HStack(spacing: 7) {
                Image(systemName: "lock").font(.system(size: 11))
                Text("Replies are sent through Telegram.")
            }
            .font(.system(size: 12.5))
            .foregroundStyle(Theme.textSubtle)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 24)
            .frame(height: 48)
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
        if let fixture {
            messages = fixture
            loading = false
            return
        }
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

extension EnvironmentValues {
    /// Messages shown instead of the server's history; the pages smoke uses it.
    @Entry var telegramConversationFixture: [ChatMessage]?
}
