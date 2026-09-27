import Foundation

extension APIClient {
    /// Invokes a documented command as the signed operator.
    func invokeCommand<T: Decodable>(
        _ commandID: String, arguments: [String: JSONValue] = [:], timeout: TimeInterval = 30
    ) async throws -> T {
        let envelope = try await send("POST", "/api/commands/v1/invoke", body: .object([
            "protocolVersion": .number(1),
            "commandId": .string(commandID),
            "contractVersion": .number(1),
            "requestId": .string(UUID().uuidString),
            "arguments": .object(arguments),
        ]), timeout: timeout)
        let decoded = try JSONDecoder().decode(CommandEnvelope<T>.self, from: JSONEncoder().encode(envelope))
        guard decoded.status == "succeeded", let data = decoded.data else {
            throw APIError(message: "\(commandID) returned \(decoded.status)")
        }
        return data
    }

    public func getMachineStatus() async throws -> MachineStatus {
        try await invokeCommand("machine.status", timeout: 60)
    }

    public func cleanMachineTarget(_ targetID: String) async throws -> CleanupResult {
        try await invokeCommand("machine.cleanup", arguments: ["targetId": .string(targetID)], timeout: 600)
    }

    public func getDiskUsage(path: String? = nil) async throws -> DiskUsageListing {
        try await invokeCommand("machine.usage", arguments: path.map { ["path": .string($0)] } ?? [:])
    }

    public func startDiskScan() async throws -> DiskScanStatus {
        try await invokeCommand("machine.scan")
    }
}
