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

/// The questions waiting for the user across conversations and channels.
extension AppStore {
    var waitingQuestions: [InputRequest] {
        var seen = Set<String>()
        return (pendingInputRequests + inputRequestQueue).filter { seen.insert($0.requestId).inserted }
    }

    func loadQuestions() async {
        guard let api else { return }
        let localInputIDsAtStart = Set(pendingInputRequests.map(\.requestId))
        guard let queue = try? await api.getJSON("/api/input-requests"), queue["items"]?.arrayValue != nil,
              let data = try? JSONEncoder().encode(queue["items"]),
              let fresh = try? JSONDecoder().decode([InputRequest].self, from: data) else { return }
        inputRequestQueue = fresh
        let freshIDs = Set(fresh.map(\.requestId))
        pendingInputRequests.removeAll {
            localInputIDsAtStart.contains($0.requestId) && !freshIDs.contains($0.requestId)
        }
    }

    /// Questions raised in other conversations send no event on this socket, so poll.
    func startQuestionPolling() {
        questionPollingTask?.cancel()
        questionPollingTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.loadQuestions()
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
            }
        }
    }
}
