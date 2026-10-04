import Foundation
import RushDinoCore

/// Agents screen state. List and detail load independently; request IDs drop
/// stale responses when the selection changes mid-flight.
extension AppStore {
    func openAgent(_ id: String) {
        selection = .workspace(.agents)
        if selectedAgentID != id {
            selectedAgentID = id
            agentRuntime = nil
        }
    }

    /// Fetches the avatar of each listed agent that is not cached yet; one that has none stays absent.
    func loadAgentAvatars() async {
        guard let api else { return }
        let missing = agents.map(\.id).filter { agentAvatars[$0] == nil && !agentsWithoutAvatar.contains($0) }
        for id in missing {
            do {
                if let data = try await api.getAgentAvatar(id) {
                    agentAvatars[id] = data
                } else {
                    agentsWithoutAvatar.insert(id)
                }
            } catch {
                continue
            }
        }
        agentAvatars = agentAvatars.filter { entry in agents.contains { $0.id == entry.key } }
    }

    func loadAgentActivity() async {
        guard let api, let working = try? await api.getWorkingAgentIDs(), working != workingAgentIDs else { return }
        workingAgentIDs = working
    }

    func loadAgents() async {
        guard let api else { return }
        let requestID = UUID()
        agentListRequestID = requestID
        if agents.isEmpty { agentListLoading = true }
        async let toolsResponse = try? api.getRegisteredTools()
        async let skillsResponse = try? api.getSkills()
        do {
            let response = try await api.getAgents()
            guard !Task.isCancelled, requestID == agentListRequestID else { return }
            if let tools = await toolsResponse?.tools, !tools.isEmpty {
                registeredTools = tools
            }
            if let skills = await skillsResponse?.items {
                availableSkills = skills
            }
            agents = response.items
            await loadAgentAvatars()
            agentListLoading = false
            agentError = nil
            if selectedAgentID == nil {
                selectedAgentID = agents.first?.id
            } else if let selected = selectedAgentID, !agents.contains(where: { $0.id == selected }) {
                selectedAgentID = nil
                agentRuntime = nil
            }
        } catch {
            guard !Task.isCancelled, requestID == agentListRequestID else { return }
            agentListLoading = false
            agentError = "Agents could not be loaded. Check the connection and retry."
        }
    }

    func loadAgentRuntime(_ id: String) async {
        guard let api else { return }
        let requestID = UUID()
        agentDetailRequestID = requestID
        agentDetailLoading = true
        do {
            let runtime = try await api.getAgentRuntime(id)
            guard !Task.isCancelled,
                  requestID == agentDetailRequestID,
                  selectedAgentID == id,
                  selection == .workspace(.agents) else { return }
            agentRuntime = runtime
            agentDetailLoading = false
            agentError = nil
        } catch {
            guard !Task.isCancelled,
                  requestID == agentDetailRequestID,
                  selectedAgentID == id,
                  selection == .workspace(.agents) else { return }
            agentDetailLoading = false
            agentError = "This agent's details could not be loaded. Reload and try again."
        }
    }

    /// Create or update agent metadata. Returns the saved agent on success.
    func saveAgentMetadata(_ request: PersistAgentRequest) async -> AgentSummary? {
        guard let api else { return nil }
        agentCommandPending = true
        agentError = nil
        do {
            let saved = try await api.persistAgent(request)
            await loadAgents()
            selectedAgentID = saved.id
            await loadAgentRuntime(saved.id)
            agentCommandPending = false
            return saved
        } catch {
            agentCommandPending = false
            if let error = error as? APIError, error.statusCode == 409 {
                agentError = "An agent with the ID \(agentID(from: request.name)) already exists. Choose another name."
            } else if let error = error as? APIError, error.statusCode == 400 || error.statusCode == 422 {
                agentError = "The server rejected these agent details. A name and description are required."
            } else {
                agentError = "The agent could not be saved. Refresh and try again."
            }
            return nil
        }
    }

    /// Delete an agent. Returns true on success.
    func deleteAgent(_ id: String) async -> Bool {
        guard let api else { return false }
        agentCommandPending = true
        agentError = nil
        do {
            try await api.deleteAgent(id)
            agents.removeAll { $0.id == id }
            if selectedAgentID == id {
                selectedAgentID = nil
                agentRuntime = nil
            }
            agentCommandPending = false
            return true
        } catch {
            agentCommandPending = false
            agentError = "The agent could not be deleted. Refresh and try again."
            return false
        }
    }

    /// Same rule as the server: lowercase ASCII words joined by single dashes.
    func agentID(from name: String) -> String {
        let mapped = name.trimmingCharacters(in: .whitespaces).lowercased().map { char -> Character in
            char.isASCII && (char.isLetter || char.isNumber) ? char : "-"
        }
        return String(mapped).split(separator: "-").joined(separator: "-")
    }

    func dismissAgentError() {
        agentError = nil
    }
}
