import Foundation
import RushDinoCore

/// Chat controls beyond sending: stop a live run and start over.
extension AppStore {
    func openMainChat() {
        selectConversation(id: Self.defaultDesktopConversationID)
    }

    func openSourceConversation(_ id: String) {
        guard !id.isEmpty else { return }
        sourceConversation = SourceConversationTarget(id: id)
    }

    /// One shortcut for the floating chat: wake it from its button, else open or shrink it.
    func toggleDock() {
        if dockCollapsed {
            dockCollapsed = false
        } else {
            agentChatVisible.toggle()
        }
    }

    func revealMainChat() {
        selectConversation(id: Self.defaultDesktopConversationID, navigate: false)
        if !showsChat {
            dockCollapsed = false
            agentChatVisible = true
        }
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

    /// The detail area shows the chat transcript.
    var showsChat: Bool {
        switch selection {
        case .conversation, .telegramConversation, .workspace(.chat), nil: true
        case .workspace, .project, .settings, .telegramChannel: false
        }
    }

    /// Stop is only possible once the server has named the run.
    var canStopRun: Bool { isSending && localRunId != nil && !chatBusy }

    var canStartNewChat: Bool {
        guard case .telegramConversation = selection else {
            return booted && !isSending && !chatBusy
            && !(messages.isEmpty && pendingApprovals.isEmpty && pendingInputRequests.isEmpty)
        }
        return false
    }

    /// Aborts the local run and ends the turn here. A running run only stops
    /// after its active step returns and sends no event when it does, so the
    /// client cannot wait for one; late chunks are dropped as remote once
    /// `localRunId` is cleared.
    func stopRun() {
        guard canStopRun, let runID = localRunId, let api else { return }
        chatBusy = true
        Task {
            defer { chatBusy = false }
            do {
                try await api.send("POST", "/api/runs/\(APIClient.pathSegment(runID))/abort")
            } catch {
                self.error = "Could not stop the run: \(error.localizedDescription)"
                return
            }
            guard localRunId == runID else { return }
            if let index = streamingIndex {
                if messages[index].content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    messages.remove(at: index)
                } else {
                    stoppedMessageIDs.insert(messages[index].id)
                }
            }
            // The server resolves the run's gates; drop their cards now.
            pendingApprovals = []
            pendingInputRequests = []
            finishStreaming()
            Task { await adoptStoppedTurnTraceID() }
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
