import Foundation
import Observation
import RushDinoCore

/// Current sidebar selection.
enum Selection: Hashable {
    case workspace(Destination)
    case conversation(String)
    case project(String)
    case settings
}

/// Settings-screen payload fetched from the server on demand.
struct SettingsData {
    var profiles: JSONValue?
    var config: JSONValue?
    var credentials: JSONValue?
}

/// Application state shared by all views. Owns the backend process,
/// API client, and chat socket.
@MainActor
@Observable
final class AppStore {
    var provider: String?
    var error: String?
    var booted = false

    var selection: Selection? = .workspace(.chat) {
        didSet {
            if case .project(let id) = selection {
                if selectedProjectID != id {
                    selectedProjectID = id
                    projectDetail = nil
                    projectWorkflows = []
                }
            } else if oldValue != selection {
                selectedProjectID = nil
            }
        }
    }
    var sidebarVisible = true
    var searchVisible = false
    static let defaultDesktopConversationID = ConversationSelection.desktopDefaultID
    /// The desktop has one chat; other threads open only via deep links
    /// (e.g. a workflow's source), so every launch starts on the desktop chat.
    private(set) var selectedConversationID = AppStore.defaultDesktopConversationID
    var conversations: [ConversationSummary] = []
    var conversationActivityCount: [String: Int] = [:]
    /// Only the selected conversation's transcript is projected into the chat.
    var messages: [ChatMessage] = []

    var composerText = ""
    var isSending = false
    var streamingMessageId: String?
    /// Run id of this window's in-flight turn, once the server accepts it.
    var localRunId: String?
    /// Another run changed this conversation while our turn was in flight.
    @ObservationIgnored private var historyStale = false
    /// When the current run started, for the live elapsed readout.
    var streamingStartedAt: Date?
    /// Assistant turns the operator stopped mid-run, labeled in the transcript.
    var stoppedMessageIDs: Set<String> = []
    /// Drives the "New Chat" confirmation, from the toolbar or ⌘N.
    var confirmingNewChat = false
    var chatBusy = false
    /// Server-wide pending approvals, shown in the Decisions panel.
    var approvalQueue: [ApprovalQueueItem] = []
    var decisionsVisible = true
    @ObservationIgnored var decisionsPollingTask: Task<Void, Never>?

    var pendingApprovals: [PendingApproval] = []
    var pendingInputRequests: [InputRequest] = []
    var latestMetrics: ConversationMetrics?
    /// Loaded JSON payloads keyed by destination.
    var resources: [Destination: JSONValue] = [:]
    /// Uncommitted Brain edits survive navigation between workspace sections.
    var brainDrafts: [String: String] = [:]
    var settings: SettingsData?
    /// A settings mutation is in flight; controls are disabled meanwhile.
    var settingsBusy = false
    var settingsError: String?
    /// Detected coding-agent CLIs; nil until the first detection finishes.
    var codingAgents: [CodingAgent]?

    /// Model profiles for the chat picker, loaded at boot and after every
    /// settings mutation (credentials decide which profiles exist).
    var profiles: [ProviderProfileSummary] = []
    var defaultProfileID: String?
    /// Available models per profile id, for the chat picker menu.
    var availableModels: [String: [AvailableModel]] = [:]
    var profilesLoading = false
    /// A profile switch is in flight; the picker is disabled meanwhile.
    var profileSwitchPending = false

    var workflows: [WorkflowSummary] = []
    var selectedWorkID: String?
    var workflowDetail: WorkflowDetail?
    var workflowListLoading = false
    var workflowDetailLoading = false
    var workflowCommandPending = false
    var workflowError: String?

    var agents: [AgentSummary] = []
    var selectedAgentID: String?
    var agentRuntime: AgentRuntime?
    var registeredTools: [RegisteredToolItem] = []
    var availableSkills: [AvailableSkill] = []
    var agentListLoading = false
    var agentDetailLoading = false
    var agentCommandPending = false
    var agentError: String?
    /// Right-side main-agent chat panel on the Agents screen.
    var agentChatVisible = true
    /// The detail area shows the Agents screen.
    var showsAgents: Bool { selection == .workspace(.agents) }

    var metricsReport: MetricsResponse?
    var metricsRange: MetricsRange = .week
    var metricsLoading = false
    var metricsError: String?

    var projects: [ProjectSummary] = []
    var selectedProjectID: String?
    var projectDetail: ProjectDetail?
    var projectWorkflows: [WorkflowSummary] = []
    var projectLoading = false
    var projectDetailLoading = false
    var projectCommandPending = false
    var projectError: String?
    var showingNewProjectSheet = false

    @ObservationIgnored private var workflowListRequestID = UUID()
    @ObservationIgnored private var workflowDetailRequestID = UUID()
    @ObservationIgnored var agentListRequestID = UUID()
    @ObservationIgnored var agentDetailRequestID = UUID()
    @ObservationIgnored var metricsRequestID = UUID()
    @ObservationIgnored var projectListRequestID = UUID()
    @ObservationIgnored var projectDetailRequestID = UUID()

    @ObservationIgnored private var backend: BackendProcess?
    @ObservationIgnored private(set) var api: APIClient?
    @ObservationIgnored private var socket: ChatSocket?
    @ObservationIgnored private var conversationSocketRequestID = UUID()
    @ObservationIgnored private var conversationListPollingTask: Task<Void, Never>?

    var selectedConversation: ConversationSummary? {
        conversations.first { $0.id == selectedConversationID }
    }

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
            await reloadConversations()
            await loadProjects()
            await loadProfiles()
            await reloadHistory()

            let socketRequestID = UUID()
            conversationSocketRequestID = socketRequestID
            await connectChatSocket(conversationID: selectedConversationID, requestID: socketRequestID)
            startDecisionsPolling()
            conversationListPollingTask = Task { [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(nanoseconds: 15_000_000_000) } catch { return }
                    guard !Task.isCancelled else { return }
                    await self?.reloadConversations()
                }
            }
        } catch {
            self.error = error.localizedDescription
        }
    }

    func shutdown() {
        conversationListPollingTask?.cancel()
        decisionsPollingTask?.cancel()
        conversationSocketRequestID = UUID()
        workflowListRequestID = UUID()
        workflowDetailRequestID = UUID()
        agentListRequestID = UUID()
        agentDetailRequestID = UUID()
        metricsRequestID = UUID()
        projectListRequestID = UUID()
        projectDetailRequestID = UUID()
        socket?.close()
        backend?.stop()
    }

    // MARK: UI actions

    /// Sends the composer text, or `text` when given (the composer is left alone).
    func sendMessage(_ override: String? = nil) {
        let text = (override ?? composerText).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isSending, !chatBusy, booted, let socket else { return }
        let conversationID = selectedConversationID
        if override == nil { composerText = "" }
        error = nil
        messages.append(ChatMessage(role: .user, content: text, createdAt: Date().ISO8601Format()))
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
                guard selectedConversationID == conversationID else { return }
                handle(.failure(error.localizedDescription))
            }
        }
    }

    func loadDestination(_ destination: Destination) {
        if destination == .search {
            searchVisible = true
            return
        }
        selection = .workspace(destination)
        if destination == .workflows {
            Task { await loadWorkflows() }
            return
        }
        if destination == .agents {
            Task { await loadAgents() }
            return
        }
        if destination == .metrics {
            Task { await loadMetricsReport() }
            return
        }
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

    func selectConversation(id: String) {
        guard !id.isEmpty else { return }
        conversationActivityCount[id] = nil
        let changed = id != selectedConversationID
        selectedConversationID = id
        selection = .conversation(id)
        guard changed else { return }

        let requestID = UUID()
        conversationSocketRequestID = requestID
        socket?.close()
        socket = nil
        isSending = false
        localRunId = nil
        streamingMessageId = nil
        streamingStartedAt = nil
        historyStale = false
        composerText = ""
        error = nil
        pendingApprovals = []
        pendingInputRequests = []
        stoppedMessageIDs = []
        messages = []
        latestMetrics = nil
        Task {
            await reloadHistory(conversationID: id, requestID: requestID)
            guard selectedConversationID == id, conversationSocketRequestID == requestID else { return }
            await connectChatSocket(conversationID: id, requestID: requestID)
        }
    }

    func openWorkflow(_ workID: String) {
        let alreadySelected = selectedWorkID == workID
        selection = .workspace(.workflows)
        selectedWorkID = workID
        if !alreadySelected {
            workflowDetail = nil
        }
    }

    func loadWorkflows() async {
        guard let api else { return }
        let requestID = UUID()
        workflowListRequestID = requestID
        workflowListLoading = workflows.isEmpty
        do {
            let response = try await api.getWorkflows()
            guard !Task.isCancelled, requestID == workflowListRequestID else { return }
            workflows = response.items
            workflowListLoading = false
            workflowError = nil
        } catch {
            guard !Task.isCancelled, requestID == workflowListRequestID else { return }
            workflowListLoading = false
            workflowError = "Workflows could not be loaded. Check the connection and retry."
        }
    }

    func loadWorkflow(_ workID: String) async {
        guard let api else { return }
        let requestID = UUID()
        workflowDetailRequestID = requestID
        workflowDetailLoading = true
        do {
            let detail = try await api.getWorkflow(workID)
            guard !Task.isCancelled,
                  requestID == workflowDetailRequestID,
                  selectedWorkID == workID,
                  selection == .workspace(.workflows) else { return }
            workflowDetail = detail
            workflowDetailLoading = false
            workflowError = nil
            if !workflows.contains(where: { $0.workId == detail.workId }) {
                workflows.insert(detail.summary, at: 0)
            } else {
                workflows = workflows.map { $0.workId == detail.workId ? detail.summary : $0 }
            }
        } catch {
            guard !Task.isCancelled,
                  requestID == workflowDetailRequestID,
                  selectedWorkID == workID,
                  selection == .workspace(.workflows) else { return }
            workflowDetailLoading = false
            workflowError = "This workflow could not be loaded. Reload and try again."
        }
    }

    @discardableResult
    func sendWorkflowAction(
        _ action: String,
        workID: String? = nil,
        expectedVersion: Int? = nil,
        graph: WorkflowGraph? = nil
    ) async -> Bool {
        guard let api, let detail = workflowDetail,
              detail.availableActions.contains(action), !workflowCommandPending else { return false }
        let targetWorkID = workID ?? detail.workId
        guard detail.workId == targetWorkID else { return false }
        workflowCommandPending = true
        workflowError = nil
        do {
            try await api.sendWorkflowCommand(
                targetWorkID,
                command: WorkflowCommandRequest(
                    action: action,
                    expectedVersion: expectedVersion ?? detail.workVersion,
                    graph: graph
                )
            )
            await loadWorkflows()
            if case .workspace(.workflows) = selection,
               let selectedWorkID {
                await loadWorkflow(selectedWorkID)
            }
            workflowCommandPending = false
            return true
        } catch {
            workflowCommandPending = false
            if let error = error as? APIError, error.statusCode == 409 {
                workflowError = "This workflow changed while you were viewing it. Reload before trying again."
            } else if let error = error as? APIError, error.statusCode == 400 || error.statusCode == 422 {
                workflowError = "The server rejected this workflow change. Review the graph and try again."
            } else {
                workflowError = "The workflow action could not be completed. Refresh and try again."
            }
            return false
        }
    }

    func dismissWorkflowError() {
        workflowError = nil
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
        case .conversation:
            selectedConversation?.displayTitle ?? "Chat"
        case .project(let id):
            projects.first(where: { $0.id == id })?.name ?? "Project Workspace"
        case .settings:
            "Settings"
        case nil:
            "RushDino"
        }
    }

    // MARK: Socket events

    private func reloadConversations() async {
        guard let api else { return }
        do {
            let response = try await api.getConversations()
            conversations = response.items.filter { $0.kind == "user" }.sorted { lhs, rhs in
                let lhsUpdated = lhs.updatedAt ?? lhs.createdAt ?? ""
                let rhsUpdated = rhs.updatedAt ?? rhs.createdAt ?? ""
                return lhsUpdated > rhsUpdated
            }
            let resolved = ConversationSelection.resolve(
                persistedID: selectedConversationID,
                available: conversations
            )
            if resolved != selectedConversationID {
                selectConversation(id: resolved)
            }
        } catch {
            // The desktop default remains usable if an older server lacks the list route.
        }
    }

    private func connectChatSocket(conversationID: String, requestID: UUID) async {
        guard let api else { return }
        guard selectedConversationID == conversationID,
              requestID == conversationSocketRequestID else { return }
        do {
            let socket = try ChatSocket(api: api, conversationID: conversationID)
            try await socket.connect(conversationID: conversationID)
            guard requestID == conversationSocketRequestID,
                  selectedConversationID == conversationID else {
                socket.close()
                return
            }
            self.socket = socket
            Task { [weak self] in
                for await event in socket.events {
                    guard let self,
                          self.selectedConversationID == conversationID,
                          self.conversationSocketRequestID == requestID else { continue }
                    self.handle(event)
                }
            }
        } catch {
            guard selectedConversationID == conversationID,
                  requestID == conversationSocketRequestID else { return }
            self.error = error.localizedDescription
        }
    }

    func reloadHistory(conversationID: String? = nil, requestID: UUID? = nil) async {
        guard let api else { return }
        let conversationID = conversationID ?? selectedConversationID
        let requestID = requestID ?? conversationSocketRequestID
        do {
            let detail = try await api.getConversation(conversationID)
            guard !Task.isCancelled,
                  selectedConversationID == conversationID,
                  conversationSocketRequestID == requestID else { return }
            messages = detail.messages
            latestMetrics = detail.latestMetrics
            for request in detail.pendingInputRequests ?? []
            where !pendingInputRequests.contains(where: { $0.requestId == request.requestId }) {
                pendingInputRequests.append(request)
            }
        } catch {
            guard !Task.isCancelled,
                  selectedConversationID == conversationID,
                  conversationSocketRequestID == requestID else { return }
            self.error = error.localizedDescription
        }
    }

    func reloadMetrics() async {
        guard let api else { return }
        let conversationID = selectedConversationID
        guard let detail = try? await api.getConversation(conversationID),
              selectedConversationID == conversationID else { return }
        latestMetrics = detail.latestMetrics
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
            } else {
                Task { await reloadMetrics() }
            }
        case .reset:
            removeStreaming()
        case .tool(let step, let runId):
            guard !isRemote(runId) else { return }
            let started = messages.lastIndex { message in
                guard let live = message.liveStep, live.state == .running else { return false }
                return step.id.isEmpty ? live.name == step.name : live.id == step.id
            }
            if step.state != .running, let index = started {
                messages[index].liveStep?.result = step.result
                messages[index].liveStep?.state = step.state
            } else {
                let message = ChatMessage(role: .tool, content: "", liveStep: step)
                messages.insert(message, at: streamingIndex ?? messages.endIndex)
            }
        case .approval(let approval):
            if !pendingApprovals.contains(where: { $0.requestId == approval.requestId }) {
                pendingApprovals.append(approval)
            }
            Task { await loadDecisions() }
        case .approvalResolved(let requestId):
            pendingApprovals.removeAll { $0.requestId == requestId }
            approvalQueue.removeAll { $0.requestId == requestId }
        case .inputRequest(let request):
            if !pendingInputRequests.contains(where: { $0.requestId == request.requestId }) {
                pendingInputRequests.append(request)
            }
        case .conversationActivity(let conversationID, _, _):
            Task { await loadDecisions() }
            if conversationID == selectedConversationID {
                remoteHistoryChanged()
            } else {
                conversationActivityCount[conversationID, default: 0] += 1
                if !conversations.contains(where: { $0.id == conversationID }) {
                    Task { await reloadConversations() }
                }
            }
        case .failure(let message):
            error = message
            removeStreaming()
        }
    }

    var streamingIndex: Int? {
        guard let id = streamingMessageId else { return nil }
        return messages.firstIndex { $0.id == id }
    }

    /// A remote run wrote to this conversation: refresh now, or after our
    /// turn finishes so the live stream is not replaced mid-run.
    private func remoteHistoryChanged() {
        if isSending {
            historyStale = true
        } else {
            Task { await reloadHistory() }
        }
    }

    func finishStreaming() {
        if let index = streamingIndex { messages[index].createdAt = Date().ISO8601Format() }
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
