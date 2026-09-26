import Foundation
import RushDinoCore

/// Project workspace state. Projects and workflows load independently;
/// request IDs drop stale responses when the selection changes mid-flight.
extension AppStore {
    func openProject(_ id: String) {
        selection = .project(id)
        if selectedProjectID != id {
            selectedProjectID = id
            projectDetail = nil
            projectWorkflows = []
        }
        Task {
            await loadProjectDetail(id)
        }
    }

    func loadProjects() async {
        guard let api else { return }
        let requestID = UUID()
        projectListRequestID = requestID
        if projects.isEmpty { projectLoading = true }
        do {
            let response = try await api.getProjects()
            guard !Task.isCancelled, requestID == projectListRequestID else { return }
            projects = response.items
            projectLoading = false
            projectError = nil

            if case .project(let id) = selection {
                if !projects.contains(where: { $0.id == id }) {
                    selection = .workspace(.chat)
                    selectedProjectID = nil
                    projectDetail = nil
                    projectWorkflows = []
                }
            }
        } catch {
            guard !Task.isCancelled, requestID == projectListRequestID else { return }
            projectLoading = false
            projectError = "Projects could not be loaded. Check connection and retry."
        }
    }

    func loadProjectDetail(_ id: String) async {
        guard let api else { return }
        let requestID = UUID()
        projectDetailRequestID = requestID
        selectedProjectID = id
        projectDetailLoading = true
        do {
            let detail = try await api.getProject(id)
            guard !Task.isCancelled,
                  requestID == projectDetailRequestID,
                  case .project(let currentID) = selection,
                  currentID == id else { return }
            projectDetail = detail
            projectWorkflows = detail.workflows
            projectDetailLoading = false
            projectError = nil
        } catch {
            guard !Task.isCancelled, requestID == projectDetailRequestID else { return }
            projectDetailLoading = false
            projectError = "Could not load project details."
        }
    }

    func loadProjectWorkflows(_ id: String) async {
        guard let api else { return }
        do {
            let response = try await api.getProjectWorkflows(id)
            guard !Task.isCancelled,
                  case .project(let currentID) = selection,
                  currentID == id else { return }
            projectWorkflows = response.items
            if let detail = projectDetail, detail.id == id {
                projectDetail = ProjectDetail(project: detail.project, workflows: response.items)
            }
        } catch {
            // Non-fatal background refresh
        }
    }

    @discardableResult
    func createProject(name: String, description: String?, path: String?) async -> ProjectSummary? {
        guard let api else { return nil }
        projectCommandPending = true
        do {
            let req = CreateProjectRequest(name: name, description: description, path: path)
            let created = try await api.createProject(req)
            projectCommandPending = false
            await loadProjects()
            openProject(created.id)
            return created
        } catch {
            projectCommandPending = false
            projectError = "Failed to create project: \(error.localizedDescription)"
            return nil
        }
    }

    @discardableResult
    func updateProject(id: String, name: String?, description: String?, path: String?) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            let req = UpdateProjectRequest(name: name, description: description, path: path)
            _ = try await api.updateProject(id, request: req)
            projectCommandPending = false
            await loadProjects()
            if selectedProjectID == id {
                await loadProjectDetail(id)
            }
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to update project: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func deleteProject(_ id: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.deleteProject(id)
            projectCommandPending = false
            if selectedProjectID == id {
                selectedProjectID = nil
                projectDetail = nil
                projectWorkflows = []
                selection = .workspace(.chat)
            }
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to delete project: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func linkWorkflowToProject(projectID: String, workID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.linkProjectWorkflow(projectID: projectID, workID: workID)
            projectCommandPending = false
            await loadProjectDetail(projectID)
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to link workflow: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func unlinkWorkflowFromProject(projectID: String, workID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.unlinkProjectWorkflow(projectID: projectID, workID: workID)
            projectCommandPending = false
            await loadProjectDetail(projectID)
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to unlink workflow: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func addProjectFolder(projectID: String, path: String, name: String? = nil) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            _ = try await api.addProjectFolder(projectID: projectID, path: path, name: name)
            projectCommandPending = false
            await loadProjectDetail(projectID)
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to add folder: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func removeProjectFolder(projectID: String, folderID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.deleteProjectFolder(projectID: projectID, folderID: folderID)
            projectCommandPending = false
            await loadProjectDetail(projectID)
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to remove folder: \(error.localizedDescription)"
            return false
        }
    }

    func dismissProjectError() {
        projectError = nil
    }
}
