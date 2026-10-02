import Foundation
import RushDinoCore

struct ChatRunSummary: Decodable {
    let id: String
    let state: String
    let traceId: String?
    let outputText: String?
    let error: String?

    var isTerminal: Bool { ["completed", "failed", "aborted"].contains(state) }
}

struct ChatRunList: Decodable {
    let items: [ChatRunSummary]
}

extension AppStore {
    func loadChatRunSummaries() async {
        guard let api else { return }
        let conversationID = selectedConversationID
        guard let list = try? await api.get(
            "/api/sessions/\(APIClient.pathSegment(conversationID))/runs?limit=100", as: ChatRunList.self
        ), selectedConversationID == conversationID else { return }
        chatRunsByTrace = Dictionary(list.items.compactMap { run in
            run.traceId.map { ($0, run) }
        }, uniquingKeysWith: { first, _ in first })
        if let lastUser = messages.last(where: { $0.role == .user }),
           let traceID = lastUser.traceId, let run = chatRunsByTrace[traceID], run.state == "failed",
           run.id == chatFailure?.runID {
            chatFailure = nil
        }
    }
}
