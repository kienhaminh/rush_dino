import Foundation
import RushDinoCore

struct ChatFailure {
    let message: String
    let prompt: String
    let projectID: String?
    let partialReply: String
    var runID: String?
}

/// Chat controls beyond sending: stop a live run and start over.
extension AppStore {
    func openMainChat() {
        selectConversation(id: Self.defaultDesktopConversationID)
    }

    func openSourceConversation(_ id: String) {
        guard !id.isEmpty else { return }
        sourceConversation = SourceConversationTarget(id: id)
    }

    func revealMainChat() {
        if !preferences.floatingChatEnabled {
            openMainChat()
            return
        }
        selectConversation(id: Self.defaultDesktopConversationID, navigate: false)
        floatingChatExpanded = true
    }

    func askInMainChat(_ prompt: String, projectID: String? = nil) {
        revealMainChat()
        dictationController.cancel()
        editedComposerProjectID = nil
        pendingComposerProjectID = nil
        pendingComposerProjectPrompt = nil
        composerText = prompt
        pendingComposerProjectID = projectID
        pendingComposerProjectPrompt = projectID.map { _ in prompt }
        let conversationID = selectedConversationID
        Task { await sendChatPromptWhenReady(prompt, conversationID: conversationID, projectID: projectID) }
    }

    func sendChatPromptWhenReady(_ prompt: String, conversationID: String, projectID: String? = nil) async {
        var attempts = 0
        while socket == nil || chatBusy || isSending, attempts < 50 {
            guard !Task.isCancelled, selectedConversationID == conversationID, composerText == prompt else { return }
            attempts += 1
            do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
        }
        guard !Task.isCancelled, selectedConversationID == conversationID, composerText == prompt else { return }
        sendMessage(projectID: projectID)
    }

    func refreshSelectedProjectAfterChatResult() {
        guard case .project(let projectID) = selection else { return }
        Task { await loadProjectDetail(projectID) }
    }

    var hasWorkspaceSelection: Bool {
        switch selection {
        case .conversation, .workspace(.chat), .settings, nil: false
        default: true
        }
    }

    var showsFloatingChat: Bool {
        hasWorkspaceSelection && workspaceSidebarVisible && preferences.floatingChatEnabled && !isShowingSettings
    }

    func toggleRightSidebar() {
        guard !isShowingSettings else { return }
        if hasWorkspaceSelection {
            workspaceSidebarVisible.toggle()
        } else { decisionsVisible.toggle() }
    }

    func showDecisions() {
        openMainChat()
        decisionsVisible = true
    }

    /// Stop is only possible once the server has named the run.
    var canStopRun: Bool { isSending && localRunId != nil && !chatBusy }

    var canStartNewChat: Bool {
        booted && !isSending && !chatBusy
            && !(messages.isEmpty && pendingApprovals.isEmpty && pendingInputRequests.isEmpty)
    }

    func stopRun() {
        guard canStopRun, let runID = localRunId, let api else { return }
        chatBusy = true
        stoppingRunID = runID
        Task {
            defer {
                if stoppingRunID == runID {
                    stoppingRunID = nil
                    chatBusy = false
                }
            }
            do {
                let path = "/api/runs/\(APIClient.pathSegment(runID))"
                let response = try await api.send("POST", "\(path)/abort")
                var run = try JSONDecoder().decode(ChatRunSummary.self, from: JSONEncoder().encode(response))
                while !run.isTerminal {
                    guard localRunId == runID, !Task.isCancelled else { return }
                    run = try await api.get("\(path)/wait?timeout_ms=1000&require_terminal=true", as: ChatRunSummary.self)
                }
                guard localRunId == runID else { return }
                if let index = streamingIndex {
                    if run.state == "aborted" { stoppedMessageIDs.insert(messages[index].id) }
                    if let output = run.outputText, !output.isEmpty { messages[index].content = output }
                    messages[index].traceId = run.traceId
                }
                if let traceID = run.traceId { chatRunsByTrace[traceID] = run }
                pendingApprovals = []
                pendingInputRequests = []
                finishStreaming()
                await loadDecisions()
            } catch {
                self.error = "Could not confirm the run has stopped: \(error.localizedDescription)"
            }
        }
    }

    /// Clears the conversation's history and runs on the server, then starts
    /// from an empty transcript.
    func startNewChat() {
        guard canStartNewChat, let api else { return }
        let conversationID = selectedConversationID
        chatBusy = true
        Task {
            defer { chatBusy = false }
            do {
                try await api.send("POST", "/api/sessions/\(APIClient.pathSegment(conversationID))/reset")
            } catch {
                self.error = "Could not start a new chat: \(error.localizedDescription)"
                return
            }
            guard selectedConversationID == conversationID else { return }
            messages = []
            pendingComposerProjectID = nil
            pendingComposerProjectPrompt = nil
            editedComposerProjectID = nil
            pendingApprovals = []
            pendingInputRequests = []
            stoppedMessageIDs = []
            chatFailure = nil
            chatRunsByTrace = [:]
            latestMetrics = nil
            error = nil
            await reloadHistory()
        }
    }

    /// Puts an earlier message back in the composer for editing.
    func editInComposer(_ text: String, projectID: String? = nil) {
        pendingComposerProjectID = nil
        pendingComposerProjectPrompt = nil
        composerText = text
        editedComposerProjectID = text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : projectID
    }

    /// Switch the chat to another model: set the profile's default model and
    /// make it the default profile. The conversation stays; the server sends
    /// the new model only the recent exchanges.
    func switchChatModel(profileID: String, model: String) {
        guard let api, !profileSwitchPending else { return }
        if profileID == defaultProfileID, currentProfile?.defaultModel == model { return }
        profileSwitchPending = true
        Task {
            defer { profileSwitchPending = false }
            do {
                try await api.setProfileModel(id: profileID, model: model)
                try await api.setDefaultProfile(id: profileID)
            } catch {
                self.error = "Could not switch model: \(error.localizedDescription)"
                return
            }
            provider = (try? await api.get("/healthz", as: HealthResponse.self))?.provider
            await loadProfiles()
            error = nil
        }
    }
}
