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
    var bootStep: BootStep = .server {
        didSet { bootStepStartedAt = Date() }
    }
    private(set) var bootStepStartedAt = Date()
    var bootFailure: String?
    /// The launch splash covers the window until boot finishes.
    var launching = true
    var dictationController = DictationController()

    var selection: Selection? = .workspace(.chat) {
        didSet {
            if oldValue != selection { dictationController.cancel() }
        }
    }
    /// Where the Settings sidebar's Back button returns to.
    var selectionBeforeSettings: Selection?
    var settingsSection: SettingsSection = .general
    var sidebarVisible = true
    var searchVisible = false
    static let defaultDesktopConversationID = ConversationSelection.desktopDefaultID
    static let executionOfflineMessage = "Connect a provider to start"
    /// The desktop has one writable chat; source histories open separately.
    private(set) var selectedConversationID = AppStore.defaultDesktopConversationID
    var conversations: [ConversationSummary] = []
    var conversationActivityCount: [String: Int] = [:]
    /// Only the selected conversation's transcript is projected into the chat.
    var messages: [ChatMessage] = []
    var historyLoading = false

    var composerText = "" {
        didSet {
            if oldValue != composerText, !applyingDictationDraft, dictationController.isActive {
                dictationController.cancel()
            }
        }
    }
    @ObservationIgnored private var applyingDictationDraft = false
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
    var dinoPanelVisible = true
    @ObservationIgnored var questionPollingTask: Task<Void, Never>?

    var pendingInputRequests: [InputRequest] = []
    /// Questions answered or skipped this session, kept in the transcript as one line each.
    var answeredQuestions: [AnsweredQuestion] = []
    /// Input requests advertised by the server-wide decisions queue.
    var inputRequestQueue: [InputRequest] = []
    var latestMetrics: ConversationMetrics?
    /// Loaded JSON payloads keyed by destination.
    var resources: [Destination: JSONValue] = [:]
    /// Uncommitted Brain edits survive navigation between workspace sections.
    var brainDrafts: [String: String] = [:]
    /// Dino's own files, listed in the settings panel.
    var dinoFiles: [DinoFile] = []
    /// The file open in the view-or-edit sheet.
    var dinoFileTarget: DinoFile.Kind?
    var skills: [SkillRecord] = []
    var skillsLoaded = false
    var skillsError: String?
    var settings: SettingsData?
    /// A settings mutation is in flight; controls are disabled meanwhile.
    var settingsBusy = false
    var settingsError: String?
    var epochRetentionReport: EpochRetentionReport?
    var epochRetentionBusy = false
    var epochRetentionCleanupRunning = false
    var epochRetentionStale = true
    var epochRetentionError: String?
    var epochRetentionMessage: String?
    @ObservationIgnored var epochRetentionRefreshQueued = false

    /// Provider connections, loaded at boot and after every settings mutation
    /// (credentials decide which profiles exist).
    var profiles: [ProviderProfileSummary] = []
    /// OpenRouter model catalogs per profile id, for Settings > Providers.
    var availableModels: [String: [AvailableModel]] = [:]
    var profilesLoading = false
    var chatReady: Bool?
    var needsProviderConnection: Bool {
        chatReady == false || (!profilesLoading && profiles.isEmpty)
    }
    var canSendChat: Bool {
        booted && !profilesLoading && !needsProviderConnection && chatReady != false
    }
    /// Whether shell commands run in the Seatbelt sandbox; nil until the server has answered.
    var shellSandbox: Bool?

    var agents: [AgentSummary] = []
    var selectedAgentID: String?
    var agentRuntime: AgentRuntime?
    var registeredTools: [RegisteredToolItem] = []
    var availableSkills: [AvailableSkill] = []
    var agentListLoading = false
    var agentDetailLoading = false
    var agentCommandPending = false
    var agentError: String?
    /// The floating chat dock is grown into a conversation (it is a pill otherwise).
    var agentChatVisible = false
    /// The floating chat dock is shrunk to its round button.
    var dockCollapsed = false
    var dockWidth: CGFloat = 440
    var dockHeight: CGFloat = 400

    /// Open trace panel; `nil` when closed.
    var traceTarget: TraceTarget?
    var sourceConversation: SourceConversationTarget?
    var backgroundRuns: [BackgroundRun] = []
    var backgroundRunsLoading = false
    var backgroundRunsError: String?
    var backgroundActionError: String?
    var showingBackgroundWork = false {
        didSet {
            guard oldValue != showingBackgroundWork else { return }
            if showingBackgroundWork {
                backgroundRunsPollingTask?.cancel()
            } else {
                startBackgroundRunsPollingIfNeeded()
            }
            if oldValue && !showingBackgroundWork { backgroundActionError = nil }
        }
    }
    var selectedBackgroundRunID: String?
    var stoppingBackgroundRunIDs: Set<String> = []

    var metricsReport: MetricsResponse?
    var metricsRange: MetricsRange = .week
    var metricsLoading = false
    var metricsError: String?
    var machineStatus: MachineStatus?
    var machineLoading = false
    var machineError: String?
    /// Cleanup target with a cleanup in flight.
    var cleaningTargetID: String?
    var lastCleanup: CleanupResult?
    var diskUsage: DiskUsageListing?
    var diskUsageError: String?
    /// Paths trashed since the last scan; hidden until the next one.
    var trashedPaths: Set<String> = []
    @ObservationIgnored var diskScanPollingTask: Task<Void, Never>?
    @ObservationIgnored var needsDiskRescan = false
    let tokenAnalytics = TokenAnalytics()

    var killSwitch: KillSwitchState?
    var killSwitchPending = false
    var conversationEpochId: String?
    var pendingPromptChanges: Bool?
    /// Agent id with a resume in flight.
    var resumingItemID: String?
    @ObservationIgnored var autonomySnapshot: AutonomySnapshot?
    @ObservationIgnored var autonomyPollingTask: Task<Void, Never>?
    @ObservationIgnored let notifier = AutonomyNotifier()

    @ObservationIgnored var agentListRequestID = UUID()
    @ObservationIgnored var agentDetailRequestID = UUID()
    @ObservationIgnored var metricsRequestID = UUID()
    @ObservationIgnored var profilesRequestID = UUID()

    @ObservationIgnored private var backend: BackendProcess?
    @ObservationIgnored var api: APIClient?
    @ObservationIgnored private(set) var socket: ChatSocket?
    @ObservationIgnored private(set) var conversationSocketRequestID = UUID()
    @ObservationIgnored private var conversationListPollingTask: Task<Void, Never>?
    @ObservationIgnored var backgroundRunsRequestID = UUID()
    @ObservationIgnored var backgroundRunsPollingTask: Task<Void, Never>?
    @ObservationIgnored var backgroundRunsPollingGeneration = UUID()
    @ObservationIgnored var backgroundRunsPollingEnabled = false

    // MARK: Lifecycle

    func boot() async {
        guard backend == nil else { return }
        do {
            let backend = try await BackendProcess.start()
            self.backend = backend
            let api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
            self.api = api
            backgroundRunsPollingEnabled = true
            let health = try? await api.get("/healthz", as: HealthResponse.self)
            provider = health?.provider
            shellSandbox = health?.shellSandbox
            if let health {
                chatReady = health.chatReady ?? health.connectionRequired.map { !$0 }
            }
            booted = true
            bootStep = .conversations
            await reloadConversations()
            await refreshBackgroundRuns()
            bootStep = .profiles
            await loadProfiles()
            bootStep = .history
            await reloadHistory()

            bootStep = .chat
            let socketRequestID = UUID()
            conversationSocketRequestID = socketRequestID
            await connectChatSocket(conversationID: selectedConversationID, requestID: socketRequestID)
            startQuestionPolling()
            startAutonomyPolling()
            conversationListPollingTask = Task { [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(nanoseconds: 15_000_000_000) } catch { return }
                    guard !Task.isCancelled else { return }
                    await self?.reloadConversations()
                }
            }
            bootStep = .ready
            try? await Task.sleep(for: .milliseconds(300))
            launching = false
        } catch {
            bootFailure = error.localizedDescription
        }
    }

    func retryBoot() {
        bootFailure = nil
        bootStep = .server
        Task { await boot() }
    }

    func shutdown() {
        dictationController.cancel()
        backgroundRunsPollingEnabled = false
        backgroundRunsPollingGeneration = UUID()
        backgroundRunsPollingTask?.cancel()
        backgroundRunsPollingTask = nil
        conversationListPollingTask?.cancel()
        questionPollingTask?.cancel()
        autonomyPollingTask?.cancel()
        conversationSocketRequestID = UUID()
        agentListRequestID = UUID()
        agentDetailRequestID = UUID()
        metricsRequestID = UUID()
        socket?.close()
        backend?.stop()
    }

    // MARK: UI actions

    /// Sends the composer text, or `text` when given (the composer is left alone).
    func sendMessage(_ override: String? = nil) {
        guard !dictationController.isActive else {
            dictationController.cancel()
            return
        }
        let text = (override ?? composerText).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isSending, !chatBusy, booted, let socket else { return }
        guard canSendChat else { return }
        let conversationID = selectedConversationID
        if override == nil { composerText = "" }
        error = nil
        messages.append(ChatMessage(
            role: .user,
            content: text,
            createdAt: Date().ISO8601Format()
        ))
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
        if destination == .agents {
            Task { await loadAgents() }
            return
        }
        if destination == .machine {
            Task { await loadMachineStatus() }
            return
        }
        if destination == .chat {
            selectConversation(id: Self.defaultDesktopConversationID, navigate: false)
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

    /// Switches the chat to `id`; `navigate: false` keeps the current screen,
    /// so the side panel carries the conversation.
    func selectConversation(id: String, navigate: Bool = true) {
        guard !id.isEmpty else { return }
        conversationActivityCount[id] = nil
        let changed = id != selectedConversationID
        if changed { dictationController.cancel() }
        selectedConversationID = id
        if navigate { selection = .conversation(id) }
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
        pendingInputRequests = []
        stoppedMessageIDs = []
        messages = []
        historyLoading = true
        latestMetrics = nil
        conversationEpochId = nil
        pendingPromptChanges = nil
        Task {
            await reloadHistory(conversationID: id, requestID: requestID)
            guard selectedConversationID == id, conversationSocketRequestID == requestID else { return }
            await connectChatSocket(conversationID: id, requestID: requestID)
        }
    }

    func applyDictationDraft(_ draft: String) {
        applyingDictationDraft = true
        composerText = draft
        applyingDictationDraft = false
    }

    /// Answer a structured input request; `values == nil` cancels it. `answer` is the one-line
    /// summary the transcript keeps of a submitted question.
    func resolveInputRequest(_ request: InputRequest, values: [String: JSONValue]?, answer: String? = nil) {
        guard let api else { return }
        var body: [String: JSONValue] = ["status": .string(values == nil ? "cancelled" : "submitted")]
        if let values { body["values"] = .object(values) }
        let anchor = messages.last?.id
        Task {
            do {
                try await api.postJSON("/api/input-requests/\(request.requestId)", body: .object(body))
                pendingInputRequests.removeAll { $0.requestId == request.requestId }
                inputRequestQueue.removeAll { $0.requestId == request.requestId }
                answeredQuestions.append(AnsweredQuestion(
                    id: request.requestId, title: request.spec.title, answer: values == nil ? nil : answer,
                    skipped: values == nil, conversationId: request.conversationId, afterMessageID: anchor
                ))
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    func dismissError() {
        error = nil
    }

    // MARK: Socket events

    func reloadConversations() async {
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
                selectConversation(id: resolved, navigate: false)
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
        let conversationID = conversationID ?? selectedConversationID
        let requestID = requestID ?? conversationSocketRequestID
        historyLoading = true
        defer {
            if selectedConversationID == conversationID, conversationSocketRequestID == requestID { historyLoading = false }
        }
        guard let api else { return }
        do {
            let detail = try await api.getConversation(conversationID, includePendingEpoch: true)
            guard !Task.isCancelled,
                  selectedConversationID == conversationID,
                  conversationSocketRequestID == requestID else { return }
            messages = detail.messages
            latestMetrics = detail.latestMetrics
            conversationEpochId = detail.epochId
            pendingPromptChanges = detail.pendingChanges
            for request in detail.pendingInputRequests ?? []
            where !pendingInputRequests.contains(where: { $0.requestId == request.requestId }) {
                pendingInputRequests.append(request)
            }
        } catch {
            let health = try? await api.get("/healthz", as: HealthResponse.self)
            if let health {
                chatReady = health.chatReady ?? health.connectionRequired.map { !$0 } ?? chatReady
            }
            let executionOffline = health?.connectionRequired == true
                || health?.chatReady == false
                || health?.status == "degraded"
            guard !Task.isCancelled,
                  selectedConversationID == conversationID,
                  conversationSocketRequestID == requestID else { return }
            self.error = executionOffline ? nil : error.localizedDescription
        }
    }

    func reloadMetrics() async {
        guard let api else { return }
        let conversationID = selectedConversationID
        guard let detail = try? await api.getConversation(conversationID),
              selectedConversationID == conversationID else { return }
        latestMetrics = detail.latestMetrics
        adoptLatestTraceID(from: detail.messages)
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
        case .completed(let assistantMessage, let runId):
            if isRemote(runId) || !isSending {
                remoteHistoryChanged()
                return
            }
            if let assistantMessage, let index = streamingIndex {
                if !assistantMessage.content.isEmpty { messages[index].content = assistantMessage.content }
                if !assistantMessage.id.isEmpty { messages[index].id = assistantMessage.id }
                messages[index].createdAt = assistantMessage.createdAt ?? messages[index].createdAt
                messages[index].traceId = assistantMessage.traceId
            }
            finishStreaming()
            if historyStale {
                historyStale = false
                Task { await reloadHistory() }
            } else {
                Task {
                    await reloadMetrics()
                    await reloadConversationEpoch()
                }
            }
        case .reset:
            removeStreaming()
            pendingPromptChanges = false
            Task { await reloadConversationEpoch() }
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
        case .inputRequest(let request):
            if !pendingInputRequests.contains(where: { $0.requestId == request.requestId }) {
                pendingInputRequests.append(request)
            }
        case .conversationActivity(let conversationID, _, _):
            Task { await loadQuestions() }
            Task { await refreshBackgroundRuns() }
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
            Task { await reloadHistory() }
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
