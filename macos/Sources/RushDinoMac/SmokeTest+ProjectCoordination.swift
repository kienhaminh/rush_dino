import Foundation
import RushDinoCore

/// Project requests keep one operator chat and deliver their separately traced synthesis to Main.
@MainActor
func projectCoordinationRoundTrip(_ api: APIClient) async throws {
    let alpha = try await api.createProject(CreateProjectRequest(name: "Smoke Alpha"))
    let beta = try await api.createProject(CreateProjectRequest(name: "Smoke Beta"))
    guard alpha.pmAgentId == nil, beta.pmAgentId == nil,
          alpha.pmSessionId == nil, beta.pmSessionId == nil else {
        throw APIError(message: "project coordination: creation assigned a permanent PM")
    }
    let main = AppStore.defaultDesktopConversationID
    let socket = try ChatSocket(api: api, conversationID: main)
    try await socket.connect(conversationID: main)
    defer { socket.close() }
    try await socket.sendChat("unknown Project", projectID: "proj_missing")
    let refused = try await firstEvent(socket.events, timeout: .seconds(10)) {
        if case .runAccepted = $0 { return true }
        if case .failure = $0 { return true }
        return false
    }
    guard case .failure = refused else { throw APIError(message: "project coordination: unknown Project accepted") }
    try await socket.sendChat("right project", projectID: alpha.id)
    let accepted = try await firstEvent(socket.events, timeout: .seconds(10)) {
        if case .runAccepted = $0 { return true }
        if case .failure = $0 { return true }
        return false
    }
    guard case .runAccepted(let runID) = accepted else { throw APIError(message: "project coordination: expected run_accepted") }
    let runPath = "/api/runs/\(APIClient.pathSegment(runID))"
    let controls = AppStore()
    controls.api = api
    controls.selection = .project(alpha.id)
    await controls.stopProjectRun(runID, projectID: alpha.id)
    guard controls.projectError == nil else { throw APIError(message: controls.projectError!) }
    let coordinator = try await api.getJSON("\(runPath)/wait?timeoutMs=10000&requireTerminal=true")
    guard ["aborted", "failed", "completed"].contains(coordinator["state"]?.stringValue ?? "") else {
        throw APIError(message: "project coordination: stopped request is not terminal")
    }

    let receiptID = "project-result-\(runID)"
    let started = Date()
    var receipts: [ChatMessage] = []
    repeat {
        receipts = try await api.getConversation(main).messages.filter { $0.id == receiptID }
        if !receipts.isEmpty { break }
        try await Task.sleep(for: .milliseconds(20))
    } while Date().timeIntervalSince(started) < 10
    guard receipts.count == 1 else {
        throw APIError(message: "project coordination: expected one Main result receipt, got \(receipts.count)")
    }

    let detail = try await api.getProject(alpha.id)
    let synthesis = detail.activity.filter { $0.id != runID }
    guard detail.conversations.isEmpty, detail.activity.contains(where: { $0.id == runID }),
          synthesis.count == 1, detail.activity.allSatisfy({ $0.conversationId == main }), detail.workflows.isEmpty else {
        throw APIError(message: "project coordination: expected request and synthesis Activity in Main with no extra user chat or Workflow, got \(detail.activity.map(\.id))")
    }
    let synthesisPath = "/api/runs/\(APIClient.pathSegment(synthesis[0].id))"
    let synthesisDetail = try await api.getJSON(synthesisPath)
    guard synthesisDetail["snapshot"]?["source"]?.stringValue == "project_synthesis",
          synthesisDetail["snapshot"]?["parentRunId"]?.stringValue == runID,
          synthesisDetail["snapshot"]?["conversationId"]?.stringValue == main else {
        throw APIError(message: "project coordination: extra Activity is not the request's Main synthesis")
    }
    let synthesisRun = try await api.getJSON("\(synthesisPath)/wait?timeoutMs=10000&requireTerminal=true")
    guard ["aborted", "failed", "completed"].contains(synthesisRun["state"]?.stringValue ?? "") else {
        throw APIError(message: "project coordination: Main synthesis is not terminal")
    }
    guard try await api.getProject(beta.id).activity.isEmpty else {
        throw APIError(message: "project coordination: request leaked into another Project's Activity")
    }
    try await api.deleteProject(alpha.id)
    try await api.deleteProject(beta.id)

    if let home = ProcessInfo.processInfo.environment["RUSHDINO_HOME"] {
        let artifact: [String: JSONValue] = [
            "coordinator": coordinator,
            "synthesis": synthesisRun,
            "receiptCount": .number(Double(receipts.count)),
            "conversationCount": .number(Double(detail.conversations.count)),
            "workflowCount": .number(Double(detail.workflows.count)),
            "activityRunIDs": .array(detail.activity.map { .string($0.id) }),
            "otherProjectActivityCount": .number(0),
            "deletedProjects": .array([.string(alpha.id), .string(beta.id)]),
        ]
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let url = URL(fileURLWithPath: home).appendingPathComponent("smoke-project-coordination.json")
        try encoder.encode(JSONValue.object(artifact)).write(to: url)
        print("smoke: Project coordination artifact \(url.path)")
    }
    print("smoke: Project creation without PM assignment, Main routing and result synthesis ok")
}
