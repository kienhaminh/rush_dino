import Foundation
import RushDinoCore

/// Project workspace state; request IDs drop stale responses when the selection changes mid-flight.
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
        guard let api, !Task.isCancelled,
              case .project(let currentID) = selection, currentID == id else { return }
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
            let current = { !Task.isCancelled && requestID == self.projectDetailRequestID && self.selection == .project(id) }
            if let specs = try? await api.getSpecs(projectID: id), current() { projectSpecs[id] = specs }
            if let uploads = try? await api.getUploads(projectID: id), current() { projectUploads[id] = uploads }
        } catch {
            guard !Task.isCancelled, requestID == projectDetailRequestID else { return }
            projectDetailLoading = false
            projectError = "Could not load project details."
        }
    }

    func refreshProjectUploads(_ id: String) async throws {
        guard let api else { return }
        projectUploads[id] = try await api.getUploads(projectID: id)
    }

    /// Opens the trace of a Project run, scoped to the conversation the run belongs to.
    func openRunTrace(_ run: ProjectActivity) {
        traceTarget = TraceTarget(traceID: run.traceId, scope: TraceQuery(conversationId: run.conversationId))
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
            await startProjectAction(
                created,
                prompt: "Initialize the assigned Project Manager for this Project. Read the Project instructions, folders, and Library, then report when you are ready.",
                title: "Initialize \(created.name) PM"
            )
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
            projectSpecs[id] = nil
            projectUploads[id] = nil
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to delete project: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func linkWorkflowToProject(projectID: String, workflowID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.linkProjectWorkflow(projectID: projectID, workflowID: workflowID)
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
    func unlinkWorkflowFromProject(projectID: String, workflowID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.unlinkProjectWorkflow(projectID: projectID, workflowID: workflowID)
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

    func isGeneratingSpecs(for project: ProjectSummary) -> Bool {
        isGeneratingSpecs(projectID: project.id, projectName: project.name)
    }

    func isGeneratingSpecs(projectID: String, projectName: String? = nil) -> Bool {
        let inBackgroundRuns = backgroundRuns.contains { run in
            run.isGeneratingSpecs && run.targetsProject(id: projectID, name: projectName)
        }
        if inBackgroundRuns { return true }

        if let activity = projectDetail?.activity, selectedProjectID == projectID {
            return activity.contains { $0.isGeneratingSpecs }
        }
        return false
    }
}
