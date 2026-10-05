import Foundation
import Observation
import RushDinoCore

/// Current sidebar selection.
enum Selection: Hashable {
    case workspace(Destination)
    case conversation(String)
    case telegramChannel
    case telegramConversation(String)
    case project(String)
    case settings
}

enum LearningReviewContext: Hashable {
    case system
    case project(String)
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
            if case .project(let id) = selection {
                if selectedProjectID != id {
                    selectedProjectID = id
                    projectDetail = nil
                    projectPlans = []
                }
            } else if oldValue != selection {
                selectedProjectID = nil
            }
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
            if oldValue != composerText {
                if composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    editedComposerProjectID = nil
                }
                if pendingComposerProjectPrompt != composerText {
                    pendingComposerProjectID = nil
                    pendingComposerProjectPrompt = nil
                }
            }
            if oldValue != composerText, !applyingDictationDraft, dictationController.isActive {
                dictationController.cancel()
            }
        }
    }
    @ObservationIgnored var pendingComposerProjectID: String?
    @ObservationIgnored var pendingComposerProjectPrompt: String?
    @ObservationIgnored var editedComposerProjectID: String?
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
    /// Detected coding-agent CLIs; nil until the first detection finishes.
    var codingAgents: [CodingAgent]?

    /// Model profiles for the chat picker, loaded at boot and after every
    /// settings mutation (credentials decide which profiles exist).
    var profiles: [ProviderProfileSummary] = []
    var chatModelChoice: ProviderModelChoice?
    @ObservationIgnored var chatModelChoiceWasPicked = false
    var backgroundModelChoice: ProviderModelChoice?
    /// Available models per profile id, for the chat picker menu.
    var availableModels: [String: [AvailableModel]] = [:]
    var profilesLoading = false
    /// A chat-wide preference update is in flight; model picks remain local and immediate.
    var chatPreferencePending = false
    var modelSelection: String = "manual"
    var chatModelModeOverride: String?
    var isAutoModel: Bool { (chatModelModeOverride ?? modelSelection) == "auto" }
    var chatReady: Bool?
    var needsProviderConnection: Bool {
        chatReady == false || (!profilesLoading && profiles.isEmpty)
    }
    var canSendChat: Bool {
        booted && !profilesLoading && !needsProviderConnection
            && chatReady != false && chatModelChoice != nil
    }
    /// Whether shell commands run in the Seatbelt sandbox; nil until the server has answered.
    var shellSandbox: Bool?
    /// Whether a TypeSafe key is set; nil until the credentials have loaded.
    var hasTypeSafeKey: Bool?
    /// Auto routes through Jev, which needs the key; without it the default model runs.
    var autoModelUnavailable: Bool { isAutoModel && hasTypeSafeKey == false }
    var currentThinkingLevel: String = "medium"

    var plans: [PlanSummary] = []
    var selectedPlanID: String?
    var planDetail: PlanDetail?
    var planListLoading = false
    var planDetailLoading = false
    var planCommandPending = false
    var planError: String?

    var agents: [AgentSummary] = []
    /// Lottie avatar file of each agent that has one, by agent id.
    var agentAvatars: [String: Data] = [:]
    /// Agents the server answered 404 for, so a reload does not ask again.
    @ObservationIgnored var agentsWithoutAvatar: Set<String> = []
    /// Agents with work running now; their avatars play.
    var workingAgentIDs: Set<String> = []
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
    var taskActivityTarget: TaskActivityTarget?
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
    /// Latest event cursor a socket notice reported per command task.
    var commandEventCursors: [String: Int] = [:]
    /// Bumped on each chat socket connect so open views re-read what they
    /// may have missed while disconnected.
    var socketGeneration = 0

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
    let tokenAnalytics = TokenAnalytics()
    let experiments = Experiments()

    var projects: [ProjectSummary] = []
    var selectedProjectID: String?
    var projectDetail: ProjectDetail?
    var projectPlans: [PlanSummary] = []
    var projectSpecs: [String: [SpecSummary]] = [:]
    var projectPins: [String: PinnedDocuments] = [:]
    var projectUploads: [String: [LibraryUpload]] = [:]
    var projectLoading = false
    var projectDetailLoading = false
    var projectCommandPending = false
    var projectError: String?
    var learningReviewsByScope: [LearningReviewContext: ProjectLearningReviewState] = [:]
    @ObservationIgnored var learningReviewRequestIDs: [LearningReviewContext: UUID] = [:]
    var learningLessons: [LearningLesson] = []
    var learningLessonsLoading = false
    var learningLessonsLoaded = false
    var learningLessonsError: String?
    var learningLessonPendingID: String?
    @ObservationIgnored var learningLessonsRequestID: UUID?
    var showingNewProjectSheet = false

    var killSwitch: KillSwitchState?
    var killSwitchPending = false
    var limitsToday: LimitsToday?
    var cronJobs: [CronJob] = []
    /// Cron job or Agent id with a resume in flight.
    var resumingItemID: String?
    @ObservationIgnored var autonomySnapshot: AutonomySnapshot?
    @ObservationIgnored var autonomyPollingTask: Task<Void, Never>?
    @ObservationIgnored let notifier = AutonomyNotifier()

    @ObservationIgnored private var planListRequestID = UUID()
    @ObservationIgnored private var planDetailRequestID = UUID()
    @ObservationIgnored var agentListRequestID = UUID()
    @ObservationIgnored var agentDetailRequestID = UUID()
    @ObservationIgnored var metricsRequestID = UUID()
    @ObservationIgnored var projectListRequestID = UUID()
    @ObservationIgnored var projectDetailRequestID = UUID()
    @ObservationIgnored var profilesRequestID = UUID()

    @ObservationIgnored private var backend: BackendProcess?
    @ObservationIgnored var api: APIClient?
    @ObservationIgnored private(set) var socket: ChatSocket?
    @ObservationIgnored private var conversationSocketRequestID = UUID()
    @ObservationIgnored private var conversationListPollingTask: Task<Void, Never>?
    @ObservationIgnored private var agentActivityPollingTask: Task<Void, Never>?
    @ObservationIgnored var backgroundRunsRequestID = UUID()
    @ObservationIgnored var backgroundRunsPollingTask: Task<Void, Never>?
    @ObservationIgnored var backgroundRunsPollingGeneration = UUID()
    @ObservationIgnored var backgroundRunsPollingEnabled = false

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
            bootStep = .projects
            await loadProjects()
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
            agentActivityPollingTask = Task { [weak self] in
                while !Task.isCancelled {
                    await self?.loadAgentActivity()
                    do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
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
        agentActivityPollingTask?.cancel()
        questionPollingTask?.cancel()
        autonomyPollingTask?.cancel()
        conversationSocketRequestID = UUID()
        planListRequestID = UUID()
        planDetailRequestID = UUID()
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
    func sendMessage(_ override: String? = nil, projectID explicitProjectID: String? = nil) {
        guard !dictationController.isActive else {
            dictationController.cancel()
            return
        }
        let text = (override ?? composerText).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isSending, !chatBusy, booted, let socket else { return }
        guard canSendChat else { return }
        let conversationID = selectedConversationID
        let draftProjectID = override == nil
            ? editedComposerProjectID
                ?? (pendingComposerProjectPrompt == text ? pendingComposerProjectID : nil)
            : nil
        let projectID = explicitProjectID
            ?? draftProjectID
            ?? selectedConversation?.projectID
        if override == nil {
            composerText = ""
            pendingComposerProjectID = nil
            pendingComposerProjectPrompt = nil
            editedComposerProjectID = nil
        }
        error = nil
        messages.append(ChatMessage(
            role: .user,
            content: text,
            createdAt: Date().ISO8601Format(),
            projectId: projectID
        ))
        let streaming = ChatMessage(role: .assistant, content: "")
        streamingMessageId = streaming.id
        messages.append(streaming)
        streamingStartedAt = Date()
        isSending = true
        localRunId = nil
        let modelChoice = chatModelChoice
        let model = isAutoModel ? nil : modelChoice?.model

        Task {
            do {
                try await socket.sendChat(
                    text,
                    thinkingMode: currentThinkingLevel,
                    projectID: projectID,
                    profileID: modelChoice?.profileID,
                    model: model
                )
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
        if destination == .plans {
            Task { await loadPlans() }
            return
        }
        if destination == .agents {
            Task { await loadAgents() }
            return
        }
        if destination == .machine {
            Task { await loadMachineStatus() }
            return
        }
        if destination == .automations { return }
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
        if conversations.contains(where: { $0.id == id && $0.source == "telegram" }) {
            selectTelegramConversation(id: id)
            return
        }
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
        pendingComposerProjectID = nil
        pendingComposerProjectPrompt = nil
        editedComposerProjectID = nil
        error = nil
        pendingInputRequests = []
        stoppedMessageIDs = []
        messages = []
        historyLoading = true
        latestMetrics = nil
        Task {
            await reloadHistory(conversationID: id, requestID: requestID)
            guard selectedConversationID == id, conversationSocketRequestID == requestID else { return }
            await connectChatSocket(conversationID: id, requestID: requestID)
        }
    }

    func selectTelegramConversation(id: String) {
        guard conversations.contains(where: { $0.id == id && $0.source == "telegram" }) else { return }
        conversationActivityCount[id] = nil
        selection = .telegramConversation(id)
    }

    func applyDictationDraft(_ draft: String) {
        applyingDictationDraft = true
        composerText = draft
        applyingDictationDraft = false
    }

    func openPlan(_ planID: String) {
        let alreadySelected = selectedPlanID == planID
        selection = .workspace(.plans)
        selectedPlanID = planID
        if !alreadySelected {
            planDetail = nil
        }
    }

    func loadPlans() async {
        guard let api else { return }
        let requestID = UUID()
        planListRequestID = requestID
        planListLoading = plans.isEmpty
        do {
            let response = try await api.getPlans()
            guard !Task.isCancelled, requestID == planListRequestID else { return }
            plans = response.items
            planListLoading = false
            planError = nil
        } catch {
            guard !Task.isCancelled, requestID == planListRequestID else { return }
            planListLoading = false
            planError = "Plans could not be loaded. Check the connection and retry."
        }
    }

    func loadPlan(_ planID: String) async {
        guard let api else { return }
        let requestID = UUID()
        planDetailRequestID = requestID
        planDetailLoading = true
        do {
            let detail = try await api.getPlan(planID)
            guard !Task.isCancelled,
                  requestID == planDetailRequestID,
                  selectedPlanID == planID,
                  selection == .workspace(.plans) else { return }
            planDetail = detail
            planDetailLoading = false
            planError = nil
            if !plans.contains(where: { $0.planId == detail.planId }) {
                plans.insert(detail.summary, at: 0)
            } else {
                plans = plans.map { $0.planId == detail.planId ? detail.summary : $0 }
            }
        } catch {
            guard !Task.isCancelled,
                  requestID == planDetailRequestID,
                  selectedPlanID == planID,
                  selection == .workspace(.plans) else { return }
            planDetailLoading = false
            planError = "This plan could not be loaded. Reload and try again."
        }
    }

    @discardableResult
    func sendPlanAction(
        _ action: String,
        planID: String? = nil,
        expectedVersion: Int? = nil,
        graph: PlanGraph? = nil
    ) async -> Bool {
        guard let api, let detail = planDetail,
              detail.availableActions.contains(action), !planCommandPending else { return false }
        let targetPlanID = planID ?? detail.planId
        guard detail.planId == targetPlanID else { return false }
        planCommandPending = true
        planError = nil
        do {
            try await api.sendPlanCommand(
                targetPlanID,
                command: PlanCommandRequest(
                    action: action,
                    expectedVersion: expectedVersion ?? detail.planVersion,
                    graph: graph
                )
            )
            await loadPlans()
            if case .workspace(.plans) = selection,
               let selectedPlanID {
                await loadPlan(selectedPlanID)
            }
            planCommandPending = false
            return true
        } catch {
            planCommandPending = false
            if let error = error as? APIError, error.code == "kill_switch_engaged" {
                planError = "The master switch is off. Turn it on before starting or resuming plans."
            } else if let error = error as? APIError, error.statusCode == 409 {
                planError = "This plan changed while you were viewing it. Reload before trying again."
            } else if let error = error as? APIError, error.statusCode == 400 || error.statusCode == 422 {
                planError = "The server rejected this plan change. Review the graph and try again."
            } else {
                planError = "The plan action could not be completed. Refresh and try again."
            }
            return false
        }
    }

    func dismissPlanError() {
        planError = nil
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
            socketGeneration += 1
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
        case .completed(let content, let runId):
            if isRemote(runId) || !isSending {
                remoteHistoryChanged()
                refreshSelectedProjectAfterChatResult()
                return
            }
            if let content, !content.isEmpty, let index = streamingIndex {
                messages[index].content = content
            }
            finishStreaming()
            refreshSelectedProjectAfterChatResult()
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
        case .commandEvent(let taskId, let cursor):
            commandEventCursors[taskId] = max(cursor, commandEventCursors[taskId] ?? 0)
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
            if case .project(let projectID) = selection {
                Task { await loadProjectDetail(projectID) }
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
