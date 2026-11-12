import Foundation
import RushDinoCore

private let astraModel = "gpt-6-astra"
private let solModel = "gpt-6-sol"

/// Drives the Experiments screen through its view state against two mock
/// models and a Git fixture Project: creates an Experiment comparing both
/// models, runs an input, reads each model's Trial side by side, and applies
/// one Trial's diff.
/// Writes `$RUSHDINO_HOME/smoke-experiments.json`.
func experimentsRoundTrip(_ api: APIClient) async throws {
    func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw APIError(message: "experiments: \(message)") }
    }
    let mock = try SmokeMockProvider { experimentReply($0) }
    let port = try await mock.start()
    defer { mock.stop() }
    let base = "http://127.0.0.1:\(port)/v1"
    var profileIDs: [String: String] = [:]
    for model in [astraModel, solModel] {
        let profile = try await api.createProfile(ProfileDraft(
            name: "Smoke \(model)", providerKind: .openai, defaultModel: model, baseURL: base, apiKey: "sk-smoke"
        ))
        guard let id = profile["id"]?.stringValue else { throw APIError(message: "experiments: profile has no id") }
        profileIDs[model] = id
    }

    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("smoke-experiments-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    try "base\n".write(to: folder.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
    for args in [["init", "-q"], ["add", "-A"], ["-c", "user.email=smoke@rushdino", "-c", "user.name=smoke", "commit", "-qm", "base"]] {
        try git(args, in: folder)
    }
    let project = try await api.createProject(CreateProjectRequest(name: "Smoke experiments", path: folder.path))

    let model = await Experiments()
    await model.loadOptions(api: api)
    let astra = ExperimentModel(profileId: profileIDs[astraModel] ?? "", model: astraModel)
    let sol = ExperimentModel(profileId: profileIDs[solModel] ?? "", model: solModel)
    let draft = ExperimentDraft(name: "Smoke: astra vs sol", description: "Which model edits better?", models: [astra, sol])
    try check(draft.validationError == nil, "draft invalid: \(draft.validationError ?? "")")
    try check(await model.create(draft, api: api), "create failed: \(await MainActor.run { model.error ?? "" })")
    let listed = await MainActor.run { model.view?.models }
    try check(listed == [astra, sol], "Experiment lists \(listed?.map(\.model) ?? [])")

    await model.run(input: "Edit the project", projectID: project.id, repeats: 1, api: api)
    try check(await MainActor.run { model.running != nil }, "run not queued: \(await MainActor.run { model.error ?? "" })")
    try check(await model.waitForRun(timeout: .seconds(60)), "Trials did not finish")
    let running = await MainActor.run { model.running }
    try check(running?.trials.allSatisfy { $0.status == .completed } == true, "Trials: \(running?.trials.map(\.status.label) ?? [])")
    try check(Set(running?.trials.map(\.epochId) ?? []).count == 1, "the Trials ran different Epochs")
    await model.loadSelected(api: api)

    guard let input = await MainActor.run(body: { model.results?.inputs.first }) else {
        throw APIError(message: "experiments: no results")
    }
    try check(input.models.map(\.model) == [astraModel, solModel], "result columns \(input.models.map(\.model))")
    let byModel = { (name: String) in input.trials.first { $0.trial.model == name } }
    guard let astraTrial = byModel(astraModel), let solTrial = byModel(solModel) else {
        throw APIError(message: "experiments: a model has no Trial")
    }
    try check(astraTrial.diff?.files.map(\.path) == ["README.md"], "astra diff \(astraTrial.diff?.files.map(\.path) ?? [])")
    try check(solTrial.diff?.files.map(\.path) == ["notes.md"], "sol diff \(solTrial.diff?.files.map(\.path) ?? [])")
    try check(solTrial.figures.toolCalls == 1, "sol figures \(solTrial.figures.toolCalls) tool calls")
    let summary = await MainActor.run { model.results?.models.map(\.model) }
    try check(summary == [astraModel, solModel], "model summary \(summary ?? [])")
    print("smoke: experiments compared \(input.models.count) models")

    guard let report = await model.apply(trialID: solTrial.id, api: api) else {
        throw APIError(message: "experiments: apply failed: \(await MainActor.run { model.error ?? "" })")
    }
    let notes = try? String(contentsOf: folder.appendingPathComponent("notes.md"), encoding: .utf8)
    try check(report.applied == ["notes.md"] && report.conflicts.isEmpty, "apply report \(report)")
    try check(notes == "Sol notes\n", "notes.md is \(notes ?? "missing")")
    let readme = try String(contentsOf: folder.appendingPathComponent("README.md"), encoding: .utf8)
    try check(readme == "base\n", "the other Trial touched README.md")
    print("smoke: experiments applied one side (\(report.applied.joined(separator: ", ")))")

    if let home = ProcessInfo.processInfo.environment["RUSHDINO_HOME"] {
        let experimentID = input.input.experimentId
        let artifact: JSONValue = .object([
            "experiment": try await api.getJSON("/api/experiments/\(APIClient.pathSegment(experimentID))"),
            "results": try await api.getJSON("/api/experiments/\(APIClient.pathSegment(experimentID))/results"),
            "apply": .object([
                "applied": .array(report.applied.map(JSONValue.string)),
                "conflicts": .array(report.conflicts.map(JSONValue.string)),
                "notesAfterApply": .string(notes ?? ""),
            ]),
            "providerRequests": .number(Double(mock.requests)),
        ])
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let url = URL(fileURLWithPath: home).appendingPathComponent("smoke-experiments.json")
        try encoder.encode(artifact).write(to: url)
        print("smoke: experiments artifact \(url.path)")
    }
    try await api.deleteProject(project.id)
    for id in profileIDs.values {
        try await api.deleteProfile(id: id)
    }
}

/// Astra reads before overwriting; Sol creates a new file. Both then answer.
private func experimentReply(_ request: JSONValue) -> String {
    let model = request["model"]?.stringValue ?? ""
    let messages = request["messages"]?.arrayValue ?? []
    let hasTools = !(request["tools"]?.arrayValue ?? []).isEmpty
    let hasWritten = messages.contains {
        ($0["tool_calls"]?.arrayValue ?? []).contains { $0["function"]?["name"]?.stringValue == "write" }
    }
    let delta: String
    if hasTools, model == astraModel, messages.last?["role"]?.stringValue == "user" {
        delta = #"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_read","type":"function","function":{"name":"read","arguments":"{\"path\":\"README.md\"}"}}]},"finish_reason":"tool_calls"}]}"#
    } else if hasTools, !hasWritten {
        let (path, content) = model == astraModel ? ("README.md", "Astra rewrote this\\\\n") : ("notes.md", "Sol notes\\\\n")
        let arguments = #"{\"path\":\"\#(path)\",\"content\":\"\#(content)\"}"#
        let id = "call_\(UUID().uuidString.prefix(8))"
        delta = #"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"\#(id)","type":"function","function":{"name":"write","arguments":"\#(arguments)"}}]},"finish_reason":"tool_calls"}]}"#
    } else if hasTools {
        delta = #"{"choices":[{"index":0,"delta":{"content":"Answer from \#(model)"},"finish_reason":"stop"}]}"#
    } else {
        delta = #"{"choices":[{"index":0,"delta":{"content":"{\"triples\": []}"},"finish_reason":"stop"}]}"#
    }
    let (prompt, completion) = model == astraModel ? (1_000, 40) : (1_500, 20)
    return SmokeMockProvider.events(delta: delta, prompt: prompt, completion: completion)
}

private func git(_ args: [String], in folder: URL) throws {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
    process.arguments = args
    process.currentDirectoryURL = folder
    try process.run()
    process.waitUntilExit()
    if process.terminationStatus != 0 {
        throw APIError(message: "experiments: git \(args.joined(separator: " ")) failed")
    }
}
