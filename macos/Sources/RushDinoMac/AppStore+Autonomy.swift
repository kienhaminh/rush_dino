import Foundation
import RushDinoCore

/// Kill switch, auto-pause, and Epoch controls. One poll feeds every
/// surface and the notification diff; the server has no event feed for these.
extension AppStore {
    var killSwitchEngaged: Bool { killSwitch?.engaged == true }

    var autoPausedCount: Int {
        agents.filter(\.health.autoPaused).count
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
        async let agentsResponse = try? api.getAgents()
        async let dreamsResponse = try? api.dreamRuns()
        let (killSwitch, agents, dreams) = await (
            killSwitchResponse, agentsResponse, dreamsResponse
        )
        if let killSwitch { self.killSwitch = killSwitch }
        if let agents { self.agents = agents.items }

        let snapshot = AutonomySnapshot(
            killSwitch: killSwitch, agents: agents?.items, dreams: dreams
        )
        .merging(fallback: autonomySnapshot)
        for alert in AutonomySnapshot.alerts(from: autonomySnapshot, to: snapshot) {
            notifier.post(alert)
        }
        autonomySnapshot = snapshot
        await reloadConversationEpoch()
    }

    func setKillSwitch(engaged: Bool) async {
        guard let api, !killSwitchPending else { return }
        killSwitchPending = true
        defer { killSwitchPending = false }
        do {
            let state = try await api.setKillSwitch(engaged: engaged)
            killSwitch = state
            // The operator's own toggle is not news; only CLI or API changes notify.
            autonomySnapshot = AutonomySnapshot(killSwitch: state, agents: nil)
                .merging(fallback: autonomySnapshot)
        } catch {
            self.error = "The master switch could not be changed: \(error.localizedDescription)"
        }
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

}
