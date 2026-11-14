import Foundation
import RushDinoCore

/// Drives the autonomy controls against the live server through the same Core
/// calls the views use, then writes what it saw to a JSON artifact.
func autonomyRoundTrip(_ api: APIClient) async throws {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "autonomy: \(message)") }
    }
    var artifact: [String: JSONValue] = [:]

    let initial = try await api.getKillSwitch()
    try check(!initial.engaged, "kill switch engaged in a fresh home")
    let engaged = try await api.setKillSwitch(engaged: true)
    try check(engaged.engaged && engaged.changedBy == "operator:desktop", "engage returned \(engaged)")
    try check(try await api.getKillSwitch().engaged, "engaged state not persisted")
    let released = try await api.setKillSwitch(engaged: false)
    let afterRelease = try await api.getKillSwitch()
    try check(!released.engaged && !afterRelease.engaged, "release did not stick")
    artifact["killSwitch"] = .object([
        "engagedBy": .string(engaged.changedBy ?? ""),
        "releasedAt": .string(released.changedAt ?? ""),
    ])
    print("smoke: kill switch engage/release ok (\(engaged.changedBy ?? "?"))")

    do {
        _ = try await api.resumeAgent("smoke-missing-agent")
        throw APIError(message: "autonomy: resuming an unknown agent succeeded")
    } catch let error as APIError where error.statusCode == 404 {}
    _ = try await api.getAgents()
    print("smoke: agent resume ok")

    if let path = ProcessInfo.processInfo.environment["RUSHDINO_SMOKE_ARTIFACT"] {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(JSONValue.object(artifact)).write(to: URL(fileURLWithPath: path))
        print("smoke: artifact \(path)")
    }
}
