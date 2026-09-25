import Foundation
import Observation
import RushDinoCore

/// Current sidebar selection.
enum Selection: Hashable {
    case workspace(Destination)
    case settings
}

/// Settings-screen payload fetched from the server on demand.
struct SettingsData {
    var profiles: JSONValue?
    var channels: JSONValue?
    var config: JSONValue?
}

/// Application state shared by all views. Owns the backend process,
/// API client, and chat socket.
@MainActor
@Observable
final class AppStore {
    var provider: String?
    var error: String?
    var booted = false

    var selection: Selection? = .workspace(.chat)
    var sidebarVisible = true
    /// History of the single main conversation shared with every channel.
    var messages: [ChatMessage] = []

    var composerText = ""
    var isSending = false
    var streamingMessageId: String?
    /// Run id of this window's in-flight turn, once the server accepts it.
    var localRunId: String?
    /// Another channel changed history while our turn was in flight.
    @ObservationIgnored private var historyStale = false
    /// When the current run started, for the live elapsed readout.
    var streamingStartedAt: Date?

    var pendingApprovals: [PendingApproval] = []
    var pendingInputRequests: [InputRequest] = []
    /// Loaded JSON payloads keyed by destination.
    var resources: [Destination: JSONValue] = [:]
    var settings: SettingsData?

    @ObservationIgnored private var backend: BackendProcess?
    @ObservationIgnored private var api: APIClient?
    @ObservationIgnored private var socket: ChatSocket?

    // MARK: Lifecycle

    func boot() async {
        guard backend == nil else { return }
        do {
            let backend = try await BackendProcess.start()
            self.backend = backend
            let api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
            self.api = api
            provider = (try? await api.get("/healthz", as: HealthResponse.self))?.provider
            booted = true
            await reloadHistory()

            let socket = try ChatSocket(api: api)
            self.socket = socket
            socket.connect()
            Task { [weak self] in
                for await event in socket.events {
                    self?.handle(event)
                }
            }
        } catch {
            self.error = error.localizedDescription
        }
    }

    func shutdown() {
        socket?.close()
        backend?.stop()
    }

    // MARK: UI actions

    func sendMessage() {
        let text = composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isSending, booted, let socket else { return }
        composerText = ""
        error = nil
        messages.append(ChatMessage(role: .user, content: text))
        let streaming = ChatMessage(role: .assistant, content: "")
        streamingMessageId = streaming.id
        messages.append(streaming)
        streamingStartedAt = Date()
        isSending = true
        localRunId = nil

        Task {
            do {
                try await socket.sendChat(text)
            } catch {
                handle(.failure(error.localizedDescription))
            }
        }
    }

    func loadDestination(_ destination: Destination) {
        selection = .workspace(destination)
        if destination == .chat {
            if !isSending { Task { await reloadHistory() } }
            return
        }
        guard let path = destination.apiPath, let api else { return }
        Task {
            do {
                resources[destination] = try await api.getJSON(path)
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    /// Open the settings screen and refresh its data from the server.
    func openSettings() {
        selection = .settings
        guard let api else { return }
        Task {
            async let profiles = try? api.getJSON("/api/profiles")
            async let channels = try? api.getJSON("/api/gateway/adapters")
            async let config = try? api.getJSON("/api/config")
            settings = SettingsData(profiles: await profiles, channels: await channels, config: await config)
        }
    }

    func decideApproval(_ requestId: String, approved: Bool) {
        guard let socket else { return }
        Task {
            do {
                try await socket.sendApproval(requestId: requestId, approved: approved)
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    /// Answer a structured input request; `values == nil` cancels it.
    func resolveInputRequest(_ requestId: String, values: [String: JSONValue]?) {
        guard let api else { return }
        var body: [String: JSONValue] = ["status": .string(values == nil ? "cancelled" : "submitted")]
        if let values { body["values"] = .object(values) }
        Task {
            do {
                try await api.postJSON("/api/input-requests/\(requestId)", body: .object(body))
                pendingInputRequests.removeAll { $0.requestId == requestId }
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    func dismissError() {
        error = nil
    }

    /// Title of the current selection, for the window toolbar.
    var detailTitle: String {
        switch selection {
        case .workspace(let destination):
            destination.title
        case .settings:
            "Settings"
        case nil:
            "RushDino"
        }
    }

    // MARK: Socket events

    private func reloadHistory() async {
        guard let api else { return }
        do {
            let detail: ConversationDetail = try await api.get("/api/conversations/main")
            messages = detail.messages
            for request in detail.pendingInputRequests ?? []
            where !pendingInputRequests.contains(where: { $0.requestId == request.requestId }) {
                pendingInputRequests.append(request)
            }
        } catch {
            self.error = error.localizedDescription
        }
    }

    /// True when a run-scoped event belongs to another channel's turn.
    private func isRemote(_ runId: String?) -> Bool {
        guard let runId else { return false }
        return runId != localRunId
    }

    func handle(_ event: ChatSocketEvent) {
        switch event {
        case .runAccepted(let runId):
            localRunId = runId
        case .chunk(let delta, let runId):
            guard !isRemote(runId) else { return }
            if let index = streamingIndex { messages[index].content += delta }
        case .completed(let content, let runId):
            if isRemote(runId) || !isSending {
                remoteHistoryChanged()
                return
            }
            if let content, !content.isEmpty, let index = streamingIndex {
                messages[index].content = content
            }
            finishStreaming()
            if historyStale {
                historyStale = false
                Task { await reloadHistory() }
            }
        case .remoteUserMessage:
            remoteHistoryChanged()
        case .reset:
            removeStreaming()
        case .tool(let name, let completed):
            messages.append(ChatMessage(role: .tool, content: "\(name) \(completed ? "completed" : "running")"))
        case .approval(let approval):
            if !pendingApprovals.contains(where: { $0.requestId == approval.requestId }) {
                pendingApprovals.append(approval)
            }
        case .approvalResolved(let requestId):
            pendingApprovals.removeAll { $0.requestId == requestId }
        case .inputRequest(let request):
            if !pendingInputRequests.contains(where: { $0.requestId == request.requestId }) {
                pendingInputRequests.append(request)
            }
        case .failure(let message):
            error = message
            removeStreaming()
        }
    }

    private var streamingIndex: Int? {
        guard let id = streamingMessageId else { return nil }
        return messages.firstIndex { $0.id == id }
    }

    /// Another channel wrote to main: refresh now, or after our turn finishes
    /// so the live stream is not replaced mid-run.
    private func remoteHistoryChanged() {
        if isSending {
            historyStale = true
        } else {
            Task { await reloadHistory() }
        }
    }

    private func finishStreaming() {
        localRunId = nil
        streamingMessageId = nil
        streamingStartedAt = nil
        isSending = false
    }

    private func removeStreaming() {
        if let index = streamingIndex { messages.remove(at: index) }
        finishStreaming()
    }
}
