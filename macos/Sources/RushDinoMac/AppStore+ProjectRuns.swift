import RushDinoCore

extension AppStore {
    func stopProjectRun(_ runID: String, projectID: String) async {
        guard let api, !projectCommandPending else { return }
        projectCommandPending = true
        defer { projectCommandPending = false }
        do {
            try await api.send("POST", "/api/runs/\(APIClient.pathSegment(runID))/abort")
            await loadProjectDetail(projectID)
        } catch {
            projectError = "Could not stop the Project request: \(error.localizedDescription)"
        }
    }
}
