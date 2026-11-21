import Foundation
import RushDinoCore

/// Chat controls beyond sending: steer a live run and start over.
extension AppStore {
    func openMainChat() {
        selectConversation(id: Self.defaultDesktopConversationID)
    }

    func openSourceConversation(_ id: String, title: String? = nil) {
        guard !id.isEmpty else { return }
        sourceConversation = SourceConversationTarget(id: id, title: title)
    }

    /// One shortcut for the floating chat: wake it from its button, else open or shrink it.
    func toggleDock() {
        if dockCollapsed {
            dockCollapsed = false
        } else {
            agentChatVisible.toggle()
        }
    }

    func revealMainChat() {
        selectConversation(id: Self.defaultDesktopConversationID, navigate: false)
        if !showsChat {
            dockCollapsed = false
            agentChatVisible = true
        }
    }

    /// The detail area shows the chat transcript.
    var showsChat: Bool {
        switch selection {
        case .conversation, .workspace(.chat), nil: true
        case .workspace, .settings: false
        }
    }

    /// The composer can send: a new turn when idle, or steering once the server has named the live run.
    var canSubmitChat: Bool { canSendChat && !chatBusy && (!isSending || localRunId != nil) }

    var canStartNewChat: Bool {
        booted && !isSending && !chatBusy
            && !(messages.isEmpty && pendingInputRequests.isEmpty)
    }

    /// Clears the conversation's history and runs on the server, then starts
    /// from an empty transcript.
    func startNewChat() {
        guard canStartNewChat, let api else { return }
        let conversationID = selectedConversationID
        chatBusy = true
        Task {
            defer { chatBusy = false }
            do {
                try await api.send("POST", "/api/sessions/\(APIClient.pathSegment(conversationID))/reset")
            } catch {
                self.error = "Could not start a new chat: \(error.localizedDescription)"
                return
            }
            guard selectedConversationID == conversationID else { return }
            messages = []
            pendingPromptChanges = false
            pendingInputRequests = []
            answeredQuestions.removeAll { $0.conversationId == nil || $0.conversationId == conversationID }
            latestMetrics = nil
            error = nil
            await reloadHistory()
        }
    }

    /// Puts an earlier message back in the composer for editing.
    func editInComposer(_ text: String) {
        composerText = text
    }
}
