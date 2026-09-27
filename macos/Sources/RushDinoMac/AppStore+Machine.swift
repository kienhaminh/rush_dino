import Foundation
import RushDinoCore

/// Host health for the Machine page; cleanup runs only from an operator click.
extension AppStore {
    static let machineReviewPrompt = """
        Check my computer's health with the machine.status command. Tell me what is using the most CPU, \
        memory and disk, whether anything looks wrong, and which cleanup targets are worth emptying and why. \
        Do not delete anything; I will clean from the Machine page.
        """

    func loadMachineStatus() async {
        guard let api, !machineLoading else { return }
        machineLoading = true
        defer { machineLoading = false }
        do {
            machineStatus = try await api.getMachineStatus()
            machineError = nil
        } catch {
            machineError = "Machine status could not be read: \(error.localizedDescription)"
        }
    }

    func cleanMachineTarget(_ targetID: String) async {
        guard let api, cleaningTargetID == nil else { return }
        cleaningTargetID = targetID
        defer { cleaningTargetID = nil }
        do {
            lastCleanup = try await api.cleanMachineTarget(targetID)
            machineError = nil
        } catch {
            machineError = "Cleanup failed: \(error.localizedDescription)"
        }
        await loadMachineStatus()
    }
}
