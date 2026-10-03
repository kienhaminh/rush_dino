import Foundation
import RushDinoCore

/// Project workspace state; request IDs drop stale responses when the selection changes mid-flight.
extension AppStore {
    func openProject(_ id: String) {
        selection = .project(id)
        if selectedProjectID != id {
            selectedProjectID = id
            projectDetail = nil
            projectPlans = []
        }
        Task {
            await loadProjectDetail(id)
        }
    }

    func askMainAboutProject(_ project: ProjectSummary, prompt: String) async {
        guard let api, !projectCommandPending else { return }
        revealMainChat()
        projectCommandPending = true
        defer { projectCommandPending = false }
        do {
            if project.pmAgentId == nil || project.pmState?.lowercased() == "failed" {
                let status = try await api.ensureProjectPM(projectID: project.id)
                if status.state.lowercased() == "failed", let error = status.error {
                    projectError = error
                }
            }
            var link = URLComponents()
            link.scheme = "rushdino"
            link.host = "projects"
            link.path = "/\(project.id)"
            guard let url = link.url else { return }
            let name = project.name.replacingOccurrences(of: "\\", with: "\\\\")
                .replacingOccurrences(of: "[", with: "\\[")
                .replacingOccurrences(of: "]", with: "\\]")
                .replacingOccurrences(of: "\n", with: " ")
            askInMainChat("[\(name)](\(url.absoluteString))\n\n\(prompt)", projectID: project.id)
        } catch {
            projectError = "Could not send the project request: \(error.localizedDescription)"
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
                    projectPlans = []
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
            projectPlans = detail.plans
            projectDetailLoading = false
            projectError = nil
            let current = { !Task.isCancelled && requestID == self.projectDetailRequestID && self.selection == .project(id) }
            if let specs = try? await api.getSpecs(projectID: id), current() { projectSpecs[id] = specs }
            if let pins = try? await api.getPins(projectID: id), current() { projectPins[id] = pins }
            if let uploads = try? await api.getUploads(projectID: id), current() { projectUploads[id] = uploads }
        } catch {
            guard !Task.isCancelled, requestID == projectDetailRequestID else { return }
            projectDetailLoading = false
            projectError = "Could not load project details."
        }
    }

    func refreshProjectPins(_ id: String) async throws {
        guard let api else { return }
        projectPins[id] = try await api.getPins(projectID: id)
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
            await askMainAboutProject(
                created,
                prompt: "Initialize the assigned Project Manager for this Project. Read the Project instructions, folders, and Library, then report when you are ready."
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
                projectPlans = []
                selection = .workspace(.chat)
            }
            projectSpecs[id] = nil
            projectPins[id] = nil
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
    func linkPlanToProject(projectID: String, planID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.linkProjectPlan(projectID: projectID, planID: planID)
            projectCommandPending = false
            await loadProjectDetail(projectID)
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to link plan: \(error.localizedDescription)"
            return false
        }
    }

    @discardableResult
    func unlinkPlanFromProject(projectID: String, planID: String) async -> Bool {
        guard let api else { return false }
        projectCommandPending = true
        do {
            try await api.unlinkProjectPlan(projectID: projectID, planID: planID)
            projectCommandPending = false
            await loadProjectDetail(projectID)
            await loadProjects()
            return true
        } catch {
            projectCommandPending = false
            projectError = "Failed to unlink plan: \(error.localizedDescription)"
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
