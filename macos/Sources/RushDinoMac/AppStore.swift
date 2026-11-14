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
/// API client, and conversation synchronization.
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
    @ObservationIgnored private var admittingChat = false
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
    @ObservationIgnored private(set) var conversationFeed: ConversationFeed?
    @ObservationIgnored private(set) var conversationRequestID = UUID()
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
            conversationFeed?.start()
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
        conversationRequestID = UUID()
        agentListRequestID = UUID()
        agentDetailRequestID = UUID()
        metricsRequestID = UUID()
        conversationFeed?.stop()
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
        guard !text.isEmpty, !admittingChat, !chatBusy, booted, let api else { return }
        guard canSendChat else { return }
        let conversationID = selectedConversationID
        let requestID = conversationRequestID
        let steering = localRunId.map { ChatSteering(runID: $0) }
        if override == nil { composerText = "" }
        error = nil
        streamingStartedAt = Date()
        isSending = true
        admittingChat = true

        Task {
            do {
                let run = try await api.submitChat(text, conversationID: conversationID, steering: steering)
                guard selectedConversationID == conversationID, conversationRequestID == requestID else { return }
                admittingChat = false
                localRunId = run.id
                conversationFeed?.observeAdmission(run)
                await reloadHistory()
            } catch {
                guard selectedConversationID == conversationID, conversationRequestID == requestID else { return }
                admittingChat = false
                self.error = "Could not confirm submission. Check the conversation before sending again: \(error.localizedDescription)"
                await reloadHistory()
                if conversationFeed?.state?.activeRun == nil { finishStreaming() }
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
        conversationRequestID = requestID
        conversationFeed?.stop()
        conversationFeed = nil
        admittingChat = false
        isSending = false
        localRunId = nil
        streamingMessageId = nil
        streamingStartedAt = nil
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
            guard selectedConversationID == id, conversationRequestID == requestID else { return }
            conversationFeed?.start()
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
        let anchor = messages.last?.id
        Task {
            do {
                try await api.answerChatInput(request.requestId, values: values, displayedCommand: request.approvalCommand)
                pendingInputRequests.removeAll { $0.requestId == request.requestId }
                inputRequestQueue.removeAll { $0.requestId == request.requestId }
                answeredQuestions.append(AnsweredQuestion(
                    id: request.requestId, title: request.spec.title, answer: values == nil ? nil : answer,
                    skipped: values == nil, conversationId: request.conversationId, afterMessageID: anchor
                ))
                await reloadHistory()
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    func dismissError() {
        error = nil
    }

    // MARK: Conversation synchronization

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

    func reloadHistory(conversationID: String? = nil, requestID: UUID? = nil) async {
        let conversationID = conversationID ?? selectedConversationID
        let requestID = requestID ?? conversationRequestID
        guard selectedConversationID == conversationID, conversationRequestID == requestID else { return }
        historyLoading = true
        defer {
            if selectedConversationID == conversationID, conversationRequestID == requestID { historyLoading = false }
        }
        guard chatReady != false else {
            conversationFeed?.stop()
            conversationFeed = nil
            return
        }
        guard let api else { return }
        if conversationFeed == nil {
            let feed = ConversationFeed(api: api, conversationID: conversationID)
            feed.onRunFailure = { [weak self] run in
                guard let self, self.selectedConversationID == conversationID,
                      self.conversationRequestID == requestID else { return }
                self.error = run.error ?? "The run failed. Open its trace for details."
            }
            feed.onChange = { [weak self, weak feed] in
                guard let self, let feed, self.selectedConversationID == conversationID,
                      self.conversationRequestID == requestID else { return }
                self.messages = feed.messages
                if let state = feed.state {
                    self.latestMetrics = state.latestMetrics
                    self.conversationEpochId = state.epochId
                    self.pendingInputRequests = state.pendingInputRequests
                    self.localRunId = state.activeRun?.id
                    self.isSending = self.admittingChat || state.activeRun != nil
                    if !self.isSending { self.streamingStartedAt = nil }
                }
                if let error = feed.error { self.error = error }
            }
            conversationFeed = feed
        }
        await conversationFeed?.refresh()
        guard selectedConversationID == conversationID, conversationRequestID == requestID else { return }
        await reloadConversationEpoch(conversationID: conversationID)
    }

    func reloadMetrics() async {
        guard let api else { return }
        let conversationID = selectedConversationID
        guard let detail = try? await api.getConversation(conversationID),
              selectedConversationID == conversationID else { return }
        latestMetrics = detail.latestMetrics
        adoptLatestTraceID(from: detail.messages)
    }

    var streamingIndex: Int? {
        guard let id = streamingMessageId else { return nil }
        return messages.firstIndex { $0.id == id }
    }

    func finishStreaming() {
        localRunId = nil
        streamingMessageId = nil
        streamingStartedAt = nil
        isSending = false
    }

}
