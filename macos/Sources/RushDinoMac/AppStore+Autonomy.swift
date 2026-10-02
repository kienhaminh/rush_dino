import Foundation
import RushDinoCore

/// Kill switch, spend, auto-pause, and configuration notifications. One poll feeds every
/// surface and the notification diff; the server has no event feed for these.
extension AppStore {
    var killSwitchEngaged: Bool { killSwitch?.engaged == true }

    var autoPausedCount: Int {
        cronJobs.filter(\.health.autoPaused).count + agents.filter(\.health.autoPaused).count
    }

    func startAutonomyPolling() {
        autonomyPollingTask?.cancel()
        autonomyPollingTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refreshAutonomy()
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
            }
        }
    }

    func refreshAutonomy() async {
        guard let api else { return }
        async let killSwitchResponse = try? api.getKillSwitch()
        async let limitsResponse = try? api.getLimitsToday()
        async let cronResponse = try? api.getCronJobs()
        async let agentsResponse = try? api.getAgents()
        let (killSwitch, limits, cron, agents) = await (killSwitchResponse, limitsResponse, cronResponse, agentsResponse)
        if let killSwitch { self.killSwitch = killSwitch }
        if let limits { limitsToday = limits }
        if let cron { cronJobs = cron.items }
        if let agents { self.agents = agents.items }

        let snapshot = AutonomySnapshot(killSwitch: killSwitch, limits: limits, cronJobs: cron?.items, agents: agents?.items)
            .merging(fallback: autonomySnapshot)
        for alert in AutonomySnapshot.alerts(from: autonomySnapshot, to: snapshot) {
            notifier.post(alert)
        }
        autonomySnapshot = snapshot
        let conversationID = selectedConversationID
        if conversationEpochID != nil,
           let diff = try? await api.getPendingEpochDiff(conversationID: conversationID),
           selectedConversationID == conversationID {
            observeConversationChanges(conversationID, changed: !diff.empty)
        }
    }

    func setKillSwitch(engaged: Bool) async {
        guard let api, !killSwitchPending else { return }
        killSwitchPending = true
        defer { killSwitchPending = false }
        do {
            let state = try await api.setKillSwitch(engaged: engaged)
            killSwitch = state
            // The operator's own toggle is not news; only CLI or API changes notify.
            autonomySnapshot = AutonomySnapshot(killSwitch: state, limits: nil, cronJobs: nil, agents: nil)
                .merging(fallback: autonomySnapshot)
            await loadPlans()
            if selection == .workspace(.plans), let selectedPlanID { await loadPlan(selectedPlanID) }
        } catch {
            self.error = "The master switch could not be changed: \(error.localizedDescription)"
        }
    }

    func resumeCronJob(_ id: String) async {
        guard let api, resumingItemID == nil else { return }
        resumingItemID = id
        defer { resumingItemID = nil }
        do {
            let job = try await api.resumeCronJob(id)
            cronJobs = cronJobs.map { $0.id == id ? job : $0 }
        } catch {
            self.error = "The automation could not be resumed: \(error.localizedDescription)"
        }
        await refreshAutonomy()
    }

    func resumeAgent(_ id: String) async {
        guard let api, resumingItemID == nil else { return }
        resumingItemID = id
        defer { resumingItemID = nil }
        do {
            _ = try await api.resumeAgent(id)
        } catch {
            agentError = "The agent could not be resumed: \(error.localizedDescription)"
        }
        await refreshAutonomy()
    }

    /// One-click resume from the Plans list, without loading the detail first.
    func resumePlan(_ plan: PlanSummary) async {
        guard let api, !planCommandPending else { return }
        planCommandPending = true
        defer { planCommandPending = false }
        do {
            try await api.sendPlanCommand(
                plan.planId,
                command: PlanCommandRequest(action: "resume", expectedVersion: plan.planVersion)
            )
        } catch let error as APIError where error.code == "kill_switch_engaged" {
            planError = "The master switch is off. Turn it on before resuming plans."
        } catch {
            planError = "The plan could not be resumed. Refresh and try again."
        }
        await loadPlans()
        if selectedPlanID == plan.planId { await loadPlan(plan.planId) }
    }

    /// Returns true when the caps were saved.
    func setProjectCaps(_ id: String, dailyUsdCap: Double?, dailyTokensCap: Int?) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        defer { projectCommandPending = false }
        do {
            _ = try await api.setProjectCaps(id, dailyUsdCap: dailyUsdCap, dailyTokensCap: dailyTokensCap)
        } catch {
            projectError = "The daily caps could not be saved: \(error.localizedDescription)"
            return false
        }
        await loadProjects()
        if selectedProjectID == id { await loadProjectDetail(id) }
        limitsToday = (try? await api.getLimitsToday()) ?? limitsToday
        return true
    }

    func observeConversationChanges(_ detail: ConversationDetail) {
        conversationEpochID = detail.epochId
        let changed = detail.epochId != nil && detail.pendingChanges == true
        observeConversationChanges(detail.id, changed: changed)
    }

    private func observeConversationChanges(_ conversationID: String, changed: Bool) {
        let previous = conversationChangesObserved.updateValue(changed, forKey: conversationID)
        if previous == false && changed {
            let title = conversations.first { $0.id == conversationID }?.title ?? "Conversation"
            notifier.post(.configurationChanged(conversation: title))
        }
    }
}
