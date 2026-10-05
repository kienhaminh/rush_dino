import Foundation
import RushDinoCore

/// Plan list, detail and commands of the Plans page.
extension AppStore {
    func openPlan(_ planID: String) {
        let alreadySelected = selectedPlanID == planID
        selection = .workspace(.plans)
        selectedPlanID = planID
        if !alreadySelected {
            planDetail = nil
        }
    }

    func loadPlans() async {
        guard let api else { return }
        let requestID = UUID()
        planListRequestID = requestID
        planListLoading = plans.isEmpty
        do {
            let response = try await api.getPlans()
            guard !Task.isCancelled, requestID == planListRequestID else { return }
            plans = response.items
            planListLoading = false
            planError = nil
        } catch {
            guard !Task.isCancelled, requestID == planListRequestID else { return }
            planListLoading = false
            planError = "Plans could not be loaded. Check the connection and retry."
        }
    }

    func loadPlan(_ planID: String) async {
        guard let api else { return }
        let requestID = UUID()
        planDetailRequestID = requestID
        planDetailLoading = true
        do {
            let detail = try await api.getPlan(planID)
            guard !Task.isCancelled,
                  requestID == planDetailRequestID,
                  selectedPlanID == planID,
                  selection == .workspace(.plans) else { return }
            planDetail = detail
            planDetailLoading = false
            planError = nil
            if !plans.contains(where: { $0.planId == detail.planId }) {
                plans.insert(detail.summary, at: 0)
            } else {
                plans = plans.map { $0.planId == detail.planId ? detail.summary : $0 }
            }
        } catch {
            guard !Task.isCancelled,
                  requestID == planDetailRequestID,
                  selectedPlanID == planID,
                  selection == .workspace(.plans) else { return }
            planDetailLoading = false
            planError = "This plan could not be loaded. Reload and try again."
        }
    }

    @discardableResult
    func sendPlanAction(
        _ action: String,
        planID: String? = nil,
        expectedVersion: Int? = nil,
        graph: PlanGraph? = nil
    ) async -> Bool {
        guard let api, let detail = planDetail,
              detail.availableActions.contains(action), !planCommandPending else { return false }
        let targetPlanID = planID ?? detail.planId
        guard detail.planId == targetPlanID else { return false }
        planCommandPending = true
        planError = nil
        do {
            try await api.sendPlanCommand(
                targetPlanID,
                command: PlanCommandRequest(
                    action: action,
                    expectedVersion: expectedVersion ?? detail.planVersion,
                    graph: graph
                )
            )
            await loadPlans()
            if case .workspace(.plans) = selection,
               let selectedPlanID {
                await loadPlan(selectedPlanID)
            }
            planCommandPending = false
            return true
        } catch {
            planCommandPending = false
            if let error = error as? APIError, error.code == "kill_switch_engaged" {
                planError = "The master switch is off. Turn it on before starting or resuming plans."
            } else if let error = error as? APIError, error.statusCode == 409 {
                planError = "This plan changed while you were viewing it. Reload before trying again."
            } else if let error = error as? APIError, error.statusCode == 400 || error.statusCode == 422 {
                planError = "The server rejected this plan change. Review the graph and try again."
            } else {
                planError = "The plan action could not be completed. Refresh and try again."
            }
            return false
        }
    }

    func dismissPlanError() {
        planError = nil
    }
}
