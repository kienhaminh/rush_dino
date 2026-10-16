import Foundation
import RushDinoCore

/// Workflow list, detail and commands of the Workflows page.
extension AppStore {
    func openWorkflow(_ workflowID: String) {
        let alreadySelected = selectedWorkflowID == workflowID
        selection = .workspace(.workflows)
        selectedWorkflowID = workflowID
        if !alreadySelected {
            workflowDetail = nil
        }
    }

    func loadWorkflows() async {
        guard let api else { return }
        let requestID = UUID()
        workflowListRequestID = requestID
        workflowListLoading = workflows.isEmpty
        do {
            let response = try await api.getWorkflows()
            guard !Task.isCancelled, requestID == workflowListRequestID else { return }
            workflows = response.items
            workflowListLoading = false
            workflowError = nil
        } catch {
            guard !Task.isCancelled, requestID == workflowListRequestID else { return }
            workflowListLoading = false
            workflowError = "Workflows could not be loaded. Check the connection and retry."
        }
    }

    func loadWorkflow(_ workflowID: String) async {
        guard let api else { return }
        let requestID = UUID()
        workflowDetailRequestID = requestID
        workflowDetailLoading = true
        do {
            let detail = try await api.getWorkflow(workflowID)
            guard !Task.isCancelled,
                  requestID == workflowDetailRequestID,
                  selectedWorkflowID == workflowID,
                  selection == .workspace(.workflows) else { return }
            workflowDetail = detail
            workflowDetailLoading = false
            workflowError = nil
            if !workflows.contains(where: { $0.workflowId == detail.workflowId }) {
                workflows.insert(detail.summary, at: 0)
            } else {
                workflows = workflows.map { $0.workflowId == detail.workflowId ? detail.summary : $0 }
            }
        } catch {
            guard !Task.isCancelled,
                  requestID == workflowDetailRequestID,
                  selectedWorkflowID == workflowID,
                  selection == .workspace(.workflows) else { return }
            workflowDetailLoading = false
            workflowError = "This workflow could not be loaded. Reload and try again."
        }
    }

    @discardableResult
    func sendWorkflowAction(
        _ action: String,
        workflowID: String? = nil,
        expectedVersion: Int? = nil,
        graph: WorkflowGraph? = nil
    ) async -> Bool {
        guard let api, let detail = workflowDetail,
              detail.availableActions.contains(action), !workflowCommandPending else { return false }
        let targetWorkflowID = workflowID ?? detail.workflowId
        guard detail.workflowId == targetWorkflowID else { return false }
        workflowCommandPending = true
        workflowError = nil
        do {
            try await api.sendWorkflowCommand(
                targetWorkflowID,
                command: WorkflowCommandRequest(
                    action: action,
                    expectedVersion: expectedVersion ?? detail.workflowVersion,
                    graph: graph
                )
            )
            await loadWorkflows()
            if case .workspace(.workflows) = selection,
               let selectedWorkflowID {
                await loadWorkflow(selectedWorkflowID)
            }
            workflowCommandPending = false
            return true
        } catch {
            workflowCommandPending = false
            if let error = error as? APIError, error.code == "kill_switch_engaged" {
                workflowError = "The master switch is off. Turn it on before starting or resuming workflows."
            } else if let error = error as? APIError, error.statusCode == 409 {
                workflowError = "This workflow changed while you were viewing it. Reload before trying again."
            } else if let error = error as? APIError, error.statusCode == 400 || error.statusCode == 422 {
                workflowError = "The server rejected this workflow change. Review the graph and try again."
            } else {
                workflowError = "The workflow action could not be completed. Refresh and try again."
            }
            return false
        }
    }

    func dismissWorkflowError() {
        workflowError = nil
    }
}
