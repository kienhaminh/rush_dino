import Foundation
import RushDinoCore

/// Drives the autonomy controls against the live server through the same Core
/// calls the views use, then writes what it saw to a JSON artifact.
func autonomyRoundTrip(_ api: APIClient) async throws {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "autonomy: \(message)") }
    }
    var artifact: [String: JSONValue] = [:]

    do {
        _ = try await api.resumeAgent("smoke-missing-agent")
        throw APIError(message: "autonomy: resuming an unknown agent succeeded")
    } catch let error as APIError where error.statusCode == 404 {}
    let agents = try await api.getAgents()
    try check(agents.items.allSatisfy { !$0.health.autoPaused }, "agent auto-paused in a fresh home")
    artifact["agents"] = .object([
        "count": .number(Double(agents.items.count)),
        "unknownResumeRefused": .bool(true),
    ])
    print("smoke: agent resume ok")

    if let path = ProcessInfo.processInfo.environment["RUSHDINO_SMOKE_ARTIFACT"] {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(JSONValue.object(artifact)).write(to: URL(fileURLWithPath: path))
        print("smoke: artifact \(path)")
    }
}
