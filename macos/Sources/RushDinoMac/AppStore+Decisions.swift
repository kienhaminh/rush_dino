import Foundation
import RushDinoCore

/// One tool approval in the Decisions panel: from the server queue (any
/// conversation, resolved over REST) or only seen on this chat's socket so far.
struct DecisionApproval: Identifiable {
    let requestId: String
    let tool: String
    let arguments: JSONValue
    let conversationId: String?
    /// Owner session for `POST /api/approval/:id`; nil for socket-only items.
    let sessionId: String?
    var id: String { requestId }
}

/// Everything waiting on the operator: tool approvals from every conversation
/// and this chat's structured input requests.
extension AppStore {
    var decisionApprovals: [DecisionApproval] {
        let queued = approvalQueue.map {
            DecisionApproval(requestId: $0.requestId, tool: $0.tool, arguments: $0.args ?? .null,
                             conversationId: $0.conversationId, sessionId: $0.sessionId)
        }
        let socketOnly = pendingApprovals
            .filter { local in !approvalQueue.contains { $0.requestId == local.requestId } }
            .map {
                DecisionApproval(requestId: $0.requestId, tool: $0.tool, arguments: $0.arguments,
                                 conversationId: selectedConversationID, sessionId: nil)
            }
        return socketOnly + queued
    }

    var decisionCount: Int { commandApprovals.count + decisionApprovals.count + pendingInputRequests.count }

    /// Where a decision came from, for its card.
    func decisionSource(_ conversationID: String?) -> String {
        guard let conversationID, conversationID != selectedConversationID else { return "This chat" }
        return conversations.first { $0.id == conversationID }?.displayTitle ?? conversationID
    }

    func loadDecisions() async {
        guard let api, let queue = try? await api.getJSON("/api/approvals") else { return }
        if let pending = queue["pending"] {
            let data = (try? JSONEncoder().encode(pending)) ?? Data()
            approvalQueue = (try? JSONDecoder().decode([ApprovalQueueItem].self, from: data)) ?? approvalQueue
        }
        if let commands = queue["commands"] {
            let data = (try? JSONEncoder().encode(commands)) ?? Data()
            commandApprovals = (try? JSONDecoder().decode([CommandApproval].self, from: data)) ?? commandApprovals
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

    func decide(_ approval: DecisionApproval, approved: Bool) {
        guard let sessionId = approval.sessionId, let api else {
            decideApproval(approval.requestId, approved: approved)
            return
        }
        approvalQueue.removeAll { $0.requestId == approval.requestId }
        pendingApprovals.removeAll { $0.requestId == approval.requestId }
        Task {
            do {
                try await api.send(
                    "POST", "/api/approval/\(APIClient.pathSegment(approval.requestId))",
                    body: .object(["approved": .bool(approved), "session_id": .string(sessionId)])
                )
            } catch {
                self.error = "Could not send the decision: \(error.localizedDescription)"
            }
            await loadDecisions()
        }
    }
}
