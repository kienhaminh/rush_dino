import Foundation
import RushDinoCore

extension AppStore {
    @discardableResult
    func startBackgroundAction(
        prompt: String,
        title: String? = nil,
        kind: BackgroundRunKind
    ) async -> BackgroundRun? {
        await submitBackgroundRun(BackgroundRunRequest(message: prompt, title: title, kind: kind))
    }

    private func submitBackgroundRun(_ request: BackgroundRunRequest) async -> BackgroundRun? {
        guard let api else {
            backgroundActionError = "The server is not ready to start background work."
            showingBackgroundWork = true
            return nil
        }
        backgroundActionError = nil
        do {
            let run = try await api.startBackgroundRun(request)
            upsertBackgroundRun(run)
            return run
        } catch {
            backgroundActionError = "Could not start background work: \(error.localizedDescription)"
            showingBackgroundWork = true
            return nil
        }
    }

    func refreshBackgroundRuns() async {
        guard let api else { return }
        let requestID = UUID()
        backgroundRunsRequestID = requestID
        if backgroundRuns.isEmpty { backgroundRunsLoading = true }
        do {
            let runs = try await api.getBackgroundRuns()
            guard !Task.isCancelled, requestID == backgroundRunsRequestID else { return }
            backgroundRuns = runs
            backgroundRunsLoading = false
            backgroundRunsError = nil
            startBackgroundRunsPollingIfNeeded()
        } catch {
            guard !Task.isCancelled, requestID == backgroundRunsRequestID else { return }
            backgroundRunsLoading = false
            backgroundRunsError = "Background work could not be refreshed: \(error.localizedDescription)"
        }
    }

    func stopBackgroundRun(_ run: BackgroundRun) async {
        guard let api, run.isActive, !stoppingBackgroundRunIDs.contains(run.id) else { return }
        stoppingBackgroundRunIDs.insert(run.id)
        defer { stoppingBackgroundRunIDs.remove(run.id) }
        do {
            try await api.send("POST", "/api/runs/\(APIClient.pathSegment(run.id))/abort")
            await refreshBackgroundRuns()
        } catch {
            backgroundActionError = "Could not stop background work: \(error.localizedDescription)"
            showingBackgroundWork = true
        }
    }

    func openBackgroundRun(_ run: BackgroundRun) {
        selectedBackgroundRunID = run.id
        showingBackgroundWork = true
    }

    func upsertBackgroundRun(_ run: BackgroundRun) {
        backgroundRunsRequestID = UUID()
        backgroundRuns.removeAll { $0.id == run.id }
        backgroundRuns.insert(run, at: 0)
        backgroundActionError = nil
        startBackgroundRunsPollingIfNeeded()
    }

    func startBackgroundRunsPollingIfNeeded() {
        guard backgroundRunsPollingEnabled,
              !showingBackgroundWork,
              backgroundRuns.contains(where: \.isActive),
              backgroundRunsPollingTask == nil else { return }
        let generation = UUID()
        backgroundRunsPollingGeneration = generation
        backgroundRunsPollingTask = Task { [weak self] in
            guard let self else { return }
            defer {
                if self.backgroundRunsPollingGeneration == generation {
                    self.backgroundRunsPollingTask = nil
                    self.startBackgroundRunsPollingIfNeeded()
                }
            }
            while !Task.isCancelled, !self.showingBackgroundWork {
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
                guard !Task.isCancelled, !self.showingBackgroundWork else { return }
                await self.refreshBackgroundRuns()
                guard self.backgroundRuns.contains(where: \.isActive) else { break }
            }
        }
    }
}

extension BackgroundRun {
    var displayTitle: String {
        title.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
            ?? inputText?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
            ?? "Background work"
    }

    var activityDate: String { updatedAt }
}

private extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}
