import RushDinoCore

extension AppStore {
    @discardableResult
    func refreshEpochRetentionReport() async -> Bool {
        guard let api else { return false }
        guard !epochRetentionBusy else {
            epochRetentionRefreshQueued = true
            return false
        }

        epochRetentionBusy = true
        epochRetentionError = nil
        epochRetentionMessage = nil
        let succeeded: Bool
        do {
            epochRetentionReport = try await api.getEpochRetentionReport()
            epochRetentionStale = false
            succeeded = true
        } catch {
            epochRetentionError = "Could not refresh cleanup status. Try again."
            epochRetentionStale = true
            succeeded = false
        }

        epochRetentionBusy = false
        if epochRetentionRefreshQueued {
            epochRetentionRefreshQueued = false
            return await refreshEpochRetentionReport()
        }
        return succeeded
    }

    @discardableResult
    func cleanUpEpochsNow() async -> Bool {
        guard let api,
              !settingsBusy,
              !epochRetentionBusy,
              !epochRetentionStale,
              epochRetentionError == nil,
              let report = epochRetentionReport,
              report.retentionDays > 0,
              report.status.eligibleEpochs > 0 || report.status.eligibleHistoryEntries > 0
        else { return false }
        if let settings {
            let savedDays = settings.config?["prompt"]?["epoch_retention_days"]?.intValue ?? 0
            guard report.retentionDays == savedDays else { return false }
        }

        epochRetentionBusy = true
        epochRetentionCleanupRunning = true
        epochRetentionError = nil
        epochRetentionMessage = nil
        do {
            let report = try await api.cleanUpEpochsNow()
            epochRetentionReport = report
            epochRetentionStale = false
            epochRetentionMessage = report.epochsDeleted == 0 && report.historyEntriesDeleted == 0
                ? "Cleanup finished. No eligible records needed removal."
                : "Cleanup removed \(report.epochsDeleted.formatted()) Epochs and \(report.historyEntriesDeleted.formatted()) history entries."
        } catch {
            epochRetentionError = "Cleanup failed. Refresh status before trying again."
            epochRetentionStale = true
            epochRetentionCleanupRunning = false
            epochRetentionBusy = false
            if epochRetentionRefreshQueued {
                epochRetentionRefreshQueued = false
                _ = await refreshEpochRetentionReport()
            }
            return false
        }

        epochRetentionCleanupRunning = false
        epochRetentionBusy = false
        if epochRetentionRefreshQueued {
            epochRetentionRefreshQueued = false
            _ = await refreshEpochRetentionReport()
        }
        return true
    }
}
