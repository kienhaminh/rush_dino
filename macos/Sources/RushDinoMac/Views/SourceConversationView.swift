import RushDinoCore
import SwiftUI

struct SourceConversationTarget: Identifiable {
    let id: String
    let title: String?

    init(id: String, title: String? = nil) {
        self.id = id
        self.title = title
    }
}

struct SourceConversationView: View {
    let store: AppStore
    let api: APIClient
    let conversationID: String
    let title: String
    let close: () -> Void
    @State private var messages: [ChatMessage] = []
    @State private var loading = true
    @State private var loadError: String?

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).font(.system(size: Theme.body, weight: .semibold))
                    Meta(text: "Source conversation · read-only history")
                }
                Spacer()
                Button("Refresh") { Task { await load() } }
                    .disabled(loading)
                Button("Done", action: close)
                    .keyboardShortcut(.cancelAction)
            }
            .padding(20)
            Rectangle().fill(Theme.border).frame(height: 1)
            if loading && messages.isEmpty {
                DinoLoader(label: "Loading conversation…")
            } else if let loadError {
                ContentUnavailableView {
                    Label("History unavailable", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(loadError)
                } actions: {
                    Button("Retry") { Task { await load() } }
                }
            } else if messages.isEmpty {
                ContentUnavailableView("No messages", systemImage: "bubble.left.and.bubble.right")
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 28) {
                        ForEach(ChatTranscript.turns(messages)) { turn in
                            switch turn {
                            case .user(let message):
                                UserTurn(message: message)
                            case .agent(let agent):
                                AgentTurnView(
                                    turn: agent, streamingSince: nil,
                                    feedback: store.replyFeedback(conversationID: conversationID, turn: agent)
                                )
                            }
                        }
                    }
                    .frame(maxWidth: Theme.column)
                    .padding(28)
                    .frame(maxWidth: .infinity)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .task(id: conversationID) { await load() }
    }

    @MainActor
    private func load() async {
        loading = true
        defer { loading = false }
        do {
            let detail = try await api.getConversation(conversationID)
            guard !Task.isCancelled else { return }
            messages = detail.messages
            loadError = nil
        } catch {
            guard !Task.isCancelled else { return }
            loadError = "Could not load this conversation. Check the server connection and retry."
        }
    }
}
