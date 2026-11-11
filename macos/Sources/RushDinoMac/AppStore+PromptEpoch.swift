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
        promptRefreshPending = true
        defer { promptRefreshPending = false }
        do {
            let response = try await api.refreshConversationPrompt(conversationID)
            conversationEpochId = response.epochId
            pendingPromptChanges = response.status == "refreshed" ? false : pendingPromptChanges
            if response.status != "refreshed" {
                await reloadConversationEpoch(conversationID: conversationID)
            }
        } catch {
            self.error = "Could not apply prompt changes: \(error.localizedDescription)"
        }
    }

    func reloadConversationEpoch(conversationID: String? = nil) async {
        guard let api else { return }
        let conversationID = conversationID ?? selectedConversationID
        guard let detail = try? await api.getConversation(conversationID, includePendingEpoch: true),
              conversationID == selectedConversationID else { return }
        conversationEpochId = detail.epochId
        pendingPromptChanges = detail.pendingChanges
    }
}
