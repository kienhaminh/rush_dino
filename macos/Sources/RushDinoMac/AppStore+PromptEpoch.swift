import Foundation
import RushDinoCore

/// Observes pending updates and automatic Epoch rebinds without reloading the transcript.
extension AppStore {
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
