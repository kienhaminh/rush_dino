import RushDinoCore

/// Trust levels from the server: Main starts at L2, a level set from Settings sticks and is restored.
@MainActor
func agentTrustRoundTrip(_ store: AppStore) async throws {
    func main() -> AgentTrust? { store.agentTrust?.first { $0.agentId == "main" } }
    await store.loadAgentTrust()
    guard let start = main(), start.level(.shell) == .l2, start.level(.files) == .l2 else {
        throw APIError(message: "trust: Main did not start at L2 for shell and files")
    }
    await store.setAgentTrust(start, .shell, .l0)
    guard let lowered = main(), lowered.level(.shell) == .l0, lowered.level(.files) == .l2 else {
        throw APIError(message: "trust: lowering Main's shell trust did not reach the server")
    }
    await store.setAgentTrust(lowered, .shell, .l2)
    guard main()?.level(.shell) == .l2 else { throw APIError(message: "trust: Main's shell trust was not restored") }
    print("smoke: agent trust level set from Settings, read back and restored")
}
