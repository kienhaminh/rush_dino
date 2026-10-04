import Foundation
import RushDinoCore

/// A question the operator answered or skipped; `afterMessageID` is where the transcript was then.
struct AnsweredQuestion: Identifiable {
    let id: String
    let title: String
    let answer: String?
    let skipped: Bool
    let conversationId: String?
    let afterMessageID: String?
}

/// Everything waiting on the operator across conversations and channels.
extension AppStore {
    var decisionInputRequests: [InputRequest] {
        var seen = Set<String>()
        return (pendingInputRequests + inputRequestQueue).filter { seen.insert($0.requestId).inserted }
    }

    var decisionCount: Int { commandApprovals.count + decisionInputRequests.count }

    /// Where a decision came from, for its card.
    func decisionSource(_ conversationID: String?) -> String {
        guard let conversationID else { return "Unknown conversation" }
        if conversationID == visibleDecisionConversationID { return "This chat" }
        return conversations.first { $0.id == conversationID }?.displayTitle ?? conversationID
    }

    private var visibleDecisionConversationID: String? {
        switch selection {
        case .conversation(let id), .telegramConversation(let id): id
        case .workspace(.chat), nil: selectedConversationID
        default: nil
        }
    }

    func loadDecisions() async {
        guard let api else { return }
        let localInputIDsAtStart = Set(pendingInputRequests.map(\.requestId))
        guard let queue = try? await api.getJSON("/api/approvals") else { return }
        if let commands = queue["commands"] {
            let data = (try? JSONEncoder().encode(commands)) ?? Data()
            commandApprovals = (try? JSONDecoder().decode([CommandApproval].self, from: data)) ?? commandApprovals
        }
        if let inputs = queue["inputs"], inputs.arrayValue != nil,
           let data = try? JSONEncoder().encode(inputs),
           let freshInputs = try? JSONDecoder().decode([InputRequest].self, from: data) {
            inputRequestQueue = freshInputs
            let freshIDs = Set(freshInputs.map(\.requestId))
            pendingInputRequests.removeAll {
                localInputIDsAtStart.contains($0.requestId) && !freshIDs.contains($0.requestId)
            }
        }
    }

    /// Resolves at the displayed version; a changed request is reloaded
    /// rather than approved blind.
    func decide(_ approval: CommandApproval, approved: Bool) {
        guard let api else { return }
        commandApprovals.removeAll { $0.id == approval.id }
        let envelope = approval.resolveEnvelope(requestID: UUID().uuidString, approved: approved)
        Task {
            do {
                try await api.send("POST", "/api/commands/v1/invoke", body: envelope)
            } catch let failure as APIError where failure.statusCode == 409 {
                self.error = "The request changed before your decision; review it again."
            } catch {
                self.error = "Could not send the decision: \(error.localizedDescription)"
            }
            await loadDecisions()
        }
    }

    /// Approvals from other conversations raise no event on this socket, so poll.
    func startDecisionsPolling() {
        decisionsPollingTask?.cancel()
        decisionsPollingTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.loadDecisions()
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
            }
        }
    }
}
