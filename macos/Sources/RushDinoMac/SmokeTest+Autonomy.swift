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

    let project = try await api.createProject(CreateProjectRequest(name: "Smoke caps"))
    let capped = try await api.setProjectCaps(project.id, dailyUsdCap: 0.5, dailyTokensCap: 1000)
    try check(capped.dailyUsdCap == 0.5 && capped.dailyTokensCap == 1000, "PATCH caps returned \(capped)")
    let limits = try await api.getLimitsToday()
    try check(limits.caps.first?.scope == "global", "caps[0] is not global")
    guard let entry = limits.project(project.id) else { throw APIError(message: "autonomy: no cap entry for project") }
    try check(entry.capUsd == 0.5 && entry.capTokens == 1000, "effective caps \(entry.capUsd as Any)/\(entry.capTokens as Any)")
    try check(entry.override?.dailyUsdCap == 0.5, "override not shown")
    let cleared = try await api.setProjectCaps(project.id, dailyUsdCap: nil, dailyTokensCap: nil)
    try check(cleared.dailyUsdCap == nil && cleared.dailyTokensCap == nil, "null did not clear the override")
    let afterClear = try await api.getLimitsToday().project(project.id)
    try check(afterClear?.override?.dailyUsdCap == nil, "cleared override still listed")
    try await api.deleteProject(project.id)
    artifact["spend"] = .object([
        "day": .string(limits.day),
        "usedUsd": .number(limits.usedUsd),
        "globalCapUsd": limits.global?.capUsd.map { .number($0) } ?? .null,
        "projectCapUsd": entry.capUsd.map { .number($0) } ?? .null,
        "projectCapTokens": entry.capTokens.map { .number(Double($0)) } ?? .null,
    ])
    print("smoke: spend today ok ($\(limits.usedUsd), \(limits.caps.count) cap scopes); project cap set/clear ok")

    let profile = try await api.createProfile(ProfileDraft(
        name: "Smoke autonomy", providerKind: .ollama, defaultModel: "smoke", baseURL: "http://127.0.0.1:9"
    ))
    guard let profileID = profile["id"]?.stringValue else { throw APIError(message: "autonomy: profile has no id") }
    try await api.setDefaultProfile(id: profileID)
    let job = try await api.postJSON("/api/cron", body: .object([
        "name": .string("Smoke job"),
        "schedule": .object(["kind": .string("every"), "interval_seconds": .number(3600)]),
        "target": .object(["kind": .string("agent_turn"), "message": .string("smoke")]),
        "enabled": .bool(false),
    ]))
    guard let jobID = job["id"]?.stringValue else { throw APIError(message: "autonomy: cron create returned no id") }
    let listed = try await api.getCronJobs().items.first { $0.id == jobID }
    try check(listed?.health == .healthy, "new cron job has health \(String(describing: listed?.health))")
    let resumed = try await api.resumeCronJob(jobID)
    try check(resumed.enabled && resumed.health.consecutiveFailures == 0, "cron resume returned \(resumed.state)")
    try await api.send("DELETE", "/api/cron/\(APIClient.pathSegment(jobID))")
    do {
        _ = try await api.resumeAgent("smoke-missing-agent")
        throw APIError(message: "autonomy: resuming an unknown agent succeeded")
    } catch let error as APIError where error.statusCode == 404 {}
    _ = try await api.getAgents()
    print("smoke: cron resume and agent resume ok")

    let desktop = ConversationSelection.desktopDefaultID
    let refresh = try await api.refreshEpoch(conversationID: desktop)
    let conversation = try await api.getConversation(desktop)
    try check(conversation.epochId == refresh.epochId, "conversation epoch \(conversation.epochId ?? "nil") != \(refresh.epochId)")
    try check(conversation.pendingChanges == false, "pending changes right after a refresh")
    let again = try await api.refreshEpoch(conversationID: desktop)
    try check(again.epochId == refresh.epochId, "repeated refresh changed the epoch")
    artifact["epoch"] = .object(["epochId": .string(refresh.epochId), "pendingChanges": .bool(refresh.pendingChanges)])
    print("smoke: apply changes now ok (\(refresh.epochId))")
    try await api.deleteProfile(id: profileID)

    if let path = ProcessInfo.processInfo.environment["RUSHDINO_SMOKE_ARTIFACT"] {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(JSONValue.object(artifact)).write(to: URL(fileURLWithPath: path))
        print("smoke: artifact \(path)")
    }
}
