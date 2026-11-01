import RushDinoCore

extension AppStore {
    func stopProjectRun(_ runID: String, projectID: String) async {
        guard let api, !projectCommandPending else { return }
        projectCommandPending = true
        do {
            try await api.send("POST", "/api/runs/\(APIClient.pathSegment(runID))/abort")
            projectCommandPending = false
            await loadProjectDetail(projectID)
        } catch {
            projectCommandPending = false
            projectError = "Could not stop the Project request: \(error.localizedDescription)"
        }
    }
}
