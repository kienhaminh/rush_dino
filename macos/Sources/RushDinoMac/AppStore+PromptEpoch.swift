import Foundation
import RushDinoCore

/// Pending prompt state for context metrics; Epoch switches happen during idle Dreaming.
extension AppStore {
    func reloadConversationEpoch(conversationID: String? = nil) async {
        guard let api else { return }
        let conversationID = conversationID ?? selectedConversationID
        guard let detail = try? await api.getConversation(conversationID, includePendingEpoch: true),
              conversationID == selectedConversationID else { return }
        conversationEpochId = detail.epochId
        pendingPromptChanges = detail.pendingChanges
    }
}
