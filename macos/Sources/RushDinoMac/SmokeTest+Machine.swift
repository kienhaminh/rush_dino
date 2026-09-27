import Foundation
import RushDinoCore

/// The Machine page's calls through the signed command route: the snapshot
/// decodes with every allowlisted target, no disk scan has run on its own, and
/// a path posing as a target id is refused before anything is deleted.
func machineRoundTrip(_ api: APIClient) async throws {
    let status = try await api.getMachineStatus()
    guard status.cleanupTargets.count == 7, status.memory != nil, status.disk != nil,
          !status.processes.topMemory.isEmpty else {
        throw APIError(message: "machine: incomplete snapshot \(status)")
    }
    let usage = try await api.getDiskUsage()
    guard usage.scan.state == "idle", usage.children.isEmpty else {
        throw APIError(message: "machine: a disk scan ran without the operator \(usage.scan)")
    }
    do {
        _ = try await api.cleanMachineTarget("../Documents")
        throw APIError(message: "machine: a path was accepted as a cleanup target")
    } catch let error as APIError where error.code == "invalid_arguments" {
        print("smoke: machine status ok (\(status.cleanupTargets.count) targets), path target refused")
    }
}
