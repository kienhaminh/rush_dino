import Foundation
import RushDinoCore

/// Menu-bar status. Agents and questions come from their own polls; this
/// poll adds the last 24 hours of usage and keeps background work fresh.
extension AppStore {
    var menuBarSummary: MenuBarSummary {
        MenuBarSummary(
            booted: booted,
            bootFailure: bootFailure,
            agents: agents,
            chatBusy: chatBusy,
            backgroundRuns: backgroundRuns,
            waitingQuestions: waitingQuestions.count,
            usage: menuBarUsage
        )
    }

    func startMenuBarPolling() {
        menuBarPollingTask?.cancel()
        menuBarPollingTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refreshMenuBar()
                do { try await Task.sleep(for: .seconds(60)) } catch { return }
            }
        }
    }

    func refreshMenuBar() async {
        guard let api else { return }
        let offset = TimeZone.current.secondsFromGMT() / 60
        if let report = try? await api.getMetrics(range: .day, tzOffsetMinutes: offset) {
            menuBarUsage = report.totals
        }
        if backgroundRunsPollingTask == nil, !showingBackgroundWork {
            await refreshBackgroundRuns()
        }
    }

    func openBackgroundWork() {
        showingBackgroundWork = true
    }
}
