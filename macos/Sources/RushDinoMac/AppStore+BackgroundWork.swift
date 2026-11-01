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
        let projectID = request.projectId
        let projectSubmission = projectID != nil
        guard !projectSubmission || !projectCommandPending else { return nil }
        if projectSubmission { projectCommandPending = true }
        defer { if projectSubmission { projectCommandPending = false } }

        backgroundActionError = nil
        do {
            let run = try await api.startBackgroundRun(request)
            upsertBackgroundRun(run)
            if let projectID, selectedProjectID == projectID {
                Task { await self.loadProjectDetail(projectID) }
            }
            return run
        } catch {
            backgroundActionError = "Could not start background work: \(error.localizedDescription)"
            showingBackgroundWork = true
            return nil
        }
    }

    @discardableResult
    func startProjectAction(
        _ project: ProjectSummary,
        prompt: String,
        title: String? = nil
    ) async -> BackgroundRun? {
        var link = URLComponents()
        link.scheme = "rushdino"
        link.host = "projects"
        link.path = "/\(project.id)"
        guard let url = link.url else {
            backgroundActionError = "Could not start background work: invalid Project link."
            showingBackgroundWork = true
            return nil
        }
        let name = project.name.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "[", with: "\\[")
            .replacingOccurrences(of: "]", with: "\\]")
            .replacingOccurrences(of: "\n", with: " ")
        return await submitBackgroundRun(
            BackgroundRunRequest(
                message: "[\(name)](\(url.absoluteString))\n\n\(prompt)",
                title: title,
                projectId: project.id
            )
        )
    }

    func refreshBackgroundRuns() async {
        guard let api else { return }
        let requestID = UUID()
        backgroundRunsRequestID = requestID
        if backgroundRuns.isEmpty { backgroundRunsLoading = true }
        do {
            let runs = try await api.getBackgroundRuns()
            guard !Task.isCancelled, requestID == backgroundRunsRequestID else { return }
            let hadActiveSpecs = backgroundRuns.contains { $0.isActive && $0.isGeneratingSpecs }
            backgroundRuns = runs
            let hasActiveSpecs = backgroundRuns.contains { $0.isActive && $0.isGeneratingSpecs }
            backgroundRunsLoading = false
            backgroundRunsError = nil
            if hadActiveSpecs && !hasActiveSpecs, let projectID = selectedProjectID {
                Task {
                    if let specs = try? await api.getSpecs(projectID: projectID) {
                        self.projectSpecs[projectID] = specs
                    }
                    await self.loadProjectDetail(projectID)
                }
            }
            startBackgroundRunsPollingIfNeeded()
        } catch {
            guard !Task.isCancelled, requestID == backgroundRunsRequestID else { return }
            backgroundRunsLoading = false
            backgroundRunsError = "Background work could not be refreshed: \(error.localizedDescription)"
        }
    }

    func stopBackgroundRun(_ run: BackgroundRun, projectID: String? = nil) async {
        guard let api, run.isActive, !stoppingBackgroundRunIDs.contains(run.id) else { return }
        let associatedProjectID = projectID ?? (projectDetail?.activity.contains { $0.id == run.id } == true ? selectedProjectID : nil)
        stoppingBackgroundRunIDs.insert(run.id)
        defer { stoppingBackgroundRunIDs.remove(run.id) }
        do {
            try await api.send("POST", "/api/runs/\(APIClient.pathSegment(run.id))/abort")
            await refreshBackgroundRuns()
            if let associatedProjectID, selectedProjectID == associatedProjectID {
                await loadProjectDetail(associatedProjectID)
            }
        } catch {
            backgroundActionError = "Could not stop background work: \(error.localizedDescription)"
            showingBackgroundWork = true
        }
    }

    func openBackgroundRun(_ run: BackgroundRun) {
        selectedBackgroundRunID = run.id
        showingBackgroundWork = true
    }

    func openBackgroundSession(_ run: BackgroundRun) {
        guard let sessionID = run.sourceConversationID else { return }
        openSourceConversation(sessionID, title: "\(run.displayTitle) · Source session")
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
                let hasSpecGen = self.backgroundRuns.contains { $0.isActive && $0.isGeneratingSpecs }
                let delay: Duration = hasSpecGen ? .seconds(2) : .seconds(10)
                do { try await Task.sleep(for: delay) } catch { return }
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
