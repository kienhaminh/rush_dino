import Foundation
import RushDinoCore

/// Chat controls beyond sending: stop a live run and start over.
extension AppStore {
    func openMainChat() {
        selectConversation(id: Self.defaultDesktopConversationID)
    }

    func openSourceConversation(_ id: String, title: String? = nil) {
        guard !id.isEmpty else { return }
        sourceConversation = SourceConversationTarget(id: id, title: title)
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
            && !(messages.isEmpty && pendingInputRequests.isEmpty)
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
            pendingInputRequests = []
            answeredQuestions.removeAll { $0.conversationId == nil || $0.conversationId == conversationID }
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

    /// Set model routing mode: "auto" (Jev decided) or "manual".
    func setModelSelection(_ mode: String) {
        guard let api, !profileSwitchPending else { return }
        modelSelection = mode
        profileSwitchPending = true
        Task {
            defer { profileSwitchPending = false }
            do {
                try await api.setModelSelection(mode == "auto" ? .auto : .manual)
                await loadProfiles()
                error = nil
            } catch {
                self.error = "Could not update model selection: \(error.localizedDescription)"
            }
        }
    }

    /// Set reasoning effort in manual mode (e.g. "low", "medium", "high").
    func setChatThinkingLevel(_ level: String) {
        guard let api, !profileSwitchPending else { return }
        currentThinkingLevel = level
        profileSwitchPending = true
        Task {
            defer { profileSwitchPending = false }
            do {
                try await api.setThinkingLevel(level)
                await loadProfiles()
                error = nil
            } catch {
                self.error = "Could not update thinking level: \(error.localizedDescription)"
            }
        }
    }
}
