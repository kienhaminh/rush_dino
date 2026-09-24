import Foundation
import Observation
import RushDinoCore

/// Current sidebar selection.
enum Selection: Hashable {
    case workspace(Destination)
    case conversation(String)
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
    var conversations: [ConversationSummary] = []
    var messages: [ChatMessage] = []
    var activeConversation: String?

    var composerText = ""
    var isSending = false
    var streamingMessageId: String?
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
            await refreshConversations()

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

        let conversationId = activeConversation
        Task {
            do {
                try await socket.sendChat(text, conversationId: conversationId)
            } catch {
                handle(.failure(error.localizedDescription))
            }
        }
    }

    func newChat() {
        guard !isSending else { return }
        activeConversation = nil
        messages.removeAll()
        composerText = ""
        pendingApprovals.removeAll()
        pendingInputRequests.removeAll()
        selection = .workspace(.chat)
    }

    func selectConversation(_ id: String) {
        guard !isSending, let api else { return }
        selection = .conversation(id)
        Task {
            do {
                let detail: ConversationDetail = try await api.get("/api/conversations/\(id)")
                activeConversation = detail.id
                messages = detail.messages
                pendingApprovals.removeAll()
                pendingInputRequests.removeAll()
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    func loadDestination(_ destination: Destination) {
        if destination == .chat {
            newChat()
            return
        }
        selection = .workspace(destination)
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
        case .conversation(let id):
            conversations.first { $0.id == id }?.title ?? "Chat"
        case .workspace(let destination):
            destination.title
        case .settings:
            "Settings"
        case nil:
            "RushDino"
        }
    }

    // MARK: Socket events

    private func refreshConversations() async {
        guard let api else { return }
        if let list = try? await api.get("/api/conversations", as: ListResponse<ConversationSummary>.self) {
            conversations = list.items
        }
    }

    func handle(_ event: ChatSocketEvent) {
        switch event {
        case .chunk(let delta, let conversationId):
            if let conversationId { activeConversation = conversationId }
            if let index = streamingIndex { messages[index].content += delta }
        case .completed(let content, let conversationId):
            if let conversationId { activeConversation = conversationId }
            if let content, !content.isEmpty, let index = streamingIndex {
                messages[index].content = content
            }
            finishStreaming()
            Task { await refreshConversations() }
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

    private func finishStreaming() {
        streamingMessageId = nil
        streamingStartedAt = nil
        isSending = false
    }

    private func removeStreaming() {
        if let index = streamingIndex { messages.remove(at: index) }
        finishStreaming()
    }
}
