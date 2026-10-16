import Foundation
import RushDinoCore

/// Host health for the Machine page; cleanup runs only from an operator click.
extension AppStore {
    static let machineReviewPrompt = """
        Check my computer's health with the machine.status command, and machine.usage for what fills the \
        disk if a scan has finished. Tell me what is using the most CPU, memory and disk, whether anything \
        looks wrong, and what is worth cleaning up and why. Do not delete anything; I will clean from the \
        Machine page.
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
        if diskUsage?.scan.finishedAt != nil {
            await startDiskScan()
        }
    }

    static func folderReviewPrompt(_ path: String) -> String {
        """
        Look at \(path) with the machine.usage command (path set to that folder) and tell me what fills it, \
        which parts are safe to delete, which are not, and why. Do not delete anything.
        """
    }

    func loadDiskUsage(path: String? = nil) async {
        guard let api else { return }
        do {
            let listing = try await api.getDiskUsage(path: path)
            diskUsage = listing
            diskUsageError = nil
            if listing.scan.scanning { pollDiskScan() }
        } catch {
            diskUsageError = "Disk usage could not be read: \(error.localizedDescription)"
        }
    }

    func startDiskScan() async {
        guard let api else { return }
        do {
            _ = try await api.startDiskScan()
            diskUsageError = nil
            pollDiskScan()
        } catch {
            diskUsageError = "The disk scan could not start: \(error.localizedDescription)"
        }
    }

    /// Refreshes progress every second; reloads the listing once the scan ends.
    private func pollDiskScan() {
        guard diskScanPollingTask == nil else { return }
        diskScanPollingTask = Task { [weak self] in
            defer { self?.diskScanPollingTask = nil }
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
                guard let self, let api = self.api else { return }
                guard let listing = try? await api.getDiskUsage(path: self.diskUsage?.path) else { continue }
                self.diskUsage = listing
                if !listing.scan.scanning {
                    self.trashedPaths = []
                    if self.needsDiskRescan {
                        self.needsDiskRescan = false
                        await self.startDiskScan()
                    }
                    return
                }
            }
        }
    }

    func openDiskFolder(_ path: String) {
        Task { await loadDiskUsage(path: path) }
    }

    /// Moves `path` to the Trash as the user; the space returns once the Trash is emptied.
    func trashDiskItem(_ path: String) {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        if let refusal = DiskTrashPolicy.refusal(path: path, home: home) {
            diskUsageError = refusal
            return
        }
        do {
            try FileManager.default.trashItem(at: URL(fileURLWithPath: path), resultingItemURL: nil)
            trashedPaths.insert(path)
            if diskScanPollingTask != nil {
                needsDiskRescan = true
            } else {
                Task { await startDiskScan() }
            }
        } catch {
            diskUsageError = "Could not move \(path) to the Trash: \(error.localizedDescription)"
        }
    }
}
