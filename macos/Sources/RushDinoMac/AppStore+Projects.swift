import Foundation
import RushDinoCore

/// Project workspace state. Projects and plans load independently;
/// request IDs drop stale responses when the selection changes mid-flight.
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

    /// Selects the project's bound conversation, creating one on first use.
    func openProjectConversation(_ project: ProjectSummary) async {
        guard let api else { return }
        let known = conversations + (projectDetail?.conversations ?? [])
        if let id = ProjectConversationPicker.pick(projectID: project.id, from: known) {
            selectConversation(id: id)
            return
        }
        projectCommandPending = true
        defer { projectCommandPending = false }
        do {
            let created = try await api.createProjectConversation(projectID: project.id, title: project.name)
            await reloadConversations()
            selectConversation(id: created.id)
        } catch {
            projectError = "Could not open the project conversation: \(error.localizedDescription)"
        }
    }

    /// Sends `prompt` in the project's conversation, opening it first. If the
    /// socket never connects, the prompt stays in the composer.
    func askInProjectChat(_ project: ProjectSummary, prompt: String) async {
        await openProjectConversation(project)
        guard selectedConversation?.projectID == project.id else { return }
        let conversationID = selectedConversationID
        composerText = prompt
        var attempts = 0
        while socket == nil || chatBusy || isSending, attempts < 50 {
            attempts += 1
            try? await Task.sleep(for: .milliseconds(100))
        }
        guard selectedConversationID == conversationID, composerText == prompt else { return }
        sendMessage()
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
            projectPlans = detail.plans
            projectDetailLoading = false
            projectError = nil
        } catch {
            guard !Task.isCancelled, requestID == projectDetailRequestID else { return }
            projectDetailLoading = false
            projectError = "Could not load project details."
        }
    }

    func loadProjectPlans(_ id: String) async {
        guard let api else { return }
        do {
            let response = try await api.getProjectPlans(id)
            guard !Task.isCancelled,
                  case .project(let currentID) = selection,
                  currentID == id else { return }
            projectPlans = response.items
            if let detail = projectDetail, detail.id == id {
                projectDetail = ProjectDetail(project: detail.project, plans: response.items)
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
                projectPlans = []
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
