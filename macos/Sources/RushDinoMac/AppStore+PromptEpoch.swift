import Foundation
import RushDinoCore

/// Pending prompt updates and the one-click apply control (Phase 1 / #87).
extension AppStore {
    var canApplyPromptChanges: Bool {
        pendingPromptChanges == true
            && !promptRefreshPending
            && !isSending
            && !chatBusy
            && booted
    }

    func applyPendingPromptChanges() async {
        guard canApplyPromptChanges, let api else { return }
        let conversationID = selectedConversationID
        let requestID = conversationSocketRequestID
        promptRefreshPending = true
        defer {
            if selectedConversationID == conversationID, conversationSocketRequestID == requestID {
                promptRefreshPending = false
            }
        }
        do {
            let response = try await api.refreshConversationPrompt(conversationID)
            guard selectedConversationID == conversationID,
                  conversationSocketRequestID == requestID else { return }
            conversationEpochId = response.epochId
            if response.status == "refreshed" {
                pendingPromptChanges = false
            }
            await reloadConversationEpoch(conversationID: conversationID)
        } catch {
            guard selectedConversationID == conversationID,
                  conversationSocketRequestID == requestID else { return }
            self.error = "Could not apply prompt changes: \(error.localizedDescription)"
        }
    }

    func reloadConversationEpoch(conversationID: String? = nil) async {
        guard let api else { return }
        let conversationID = conversationID ?? selectedConversationID
        let requestID = conversationSocketRequestID
        guard let detail = try? await api.getConversation(conversationID, includePendingEpoch: true),
              conversationID == selectedConversationID,
              conversationSocketRequestID == requestID else { return }
        conversationEpochId = detail.epochId
        pendingPromptChanges = detail.pendingChanges
    }
}
