import Foundation
import RushDinoCore

private let astraModel = "gpt-6-astra"
private let solModel = "gpt-6-sol"

/// Drives the Experiments screen through its view state against two mock
/// models and a Git fixture Project: builds two Variants, runs an input,
/// records a verdict with a winner and a 👎, and applies the winner's diff.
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
    let offered = await MainActor.run { model.options.tools }
    try check(offered.contains("write"), "editor does not offer write")
    try check(!offered.contains("request_user_input"), "editor offers a tool blocked in Trials")
    let prefilled = await MainActor.run { model.options.agentPrompt != nil && model.options.userPreferences != nil }
    try check(prefilled, "prompt layers are not pre-filled from AGENTS.md and USER.md")
    try check(await model.create(name: "Smoke: astra vs sol", description: "Which model edits better?", api: api), "create failed")

    var astra = VariantDraft(name: "Astra")
    astra.profileId = profileIDs[astraModel]
    var sol = VariantDraft(name: "Sol, lean")
    sol.profileId = profileIDs[solModel]
    let skills = await MainActor.run { model.options.skills }
    if let first = skills.first { sol.toggle(skill: first, available: skills) }
    var saves: [VariantSaved] = []
    for draft in [astra, sol] {
        guard let saved = await model.save(draft, api: api) else {
            throw APIError(message: "experiments: saving \(draft.name) failed: \(await MainActor.run { model.error ?? "" })")
        }
        try check(saved.created, "\(draft.name) was not created")
        saves.append(saved)
    }
    guard let leanDelta = saves[1].deltas.first(where: { $0.variantId == saves[0].variant.id }) else {
        throw APIError(message: "experiments: no delta against the other Variant")
    }
    try check(Set(saves[0].variant.spec.skills) == Set(skills), "untouched Variant lost skills")
    try check(Set(saves[1].variant.spec.skills) == Set(skills.dropFirst()), "lean Variant did not remove exactly the selected skill")
    if !skills.isEmpty {
        let reduction = saves[1].variant.tokens.skillIndex - saves[0].variant.tokens.skillIndex
        try check(reduction < 0 && leanDelta.tokens.skillIndex == reduction,
                  "dropping a skill did not report the smaller skill index against the other Variant")
    }
    print("smoke: experiments variants saved (sol vs astra \(TokenDelta.signed(leanDelta.tokens.total)) tokens)")

    await model.run(input: "Edit the project", projectID: project.id, repeats: 1, api: api)
    try check(await MainActor.run { model.running != nil }, "run not queued: \(await MainActor.run { model.error ?? "" })")
    try check(await model.waitForRun(timeout: .seconds(60)), "Trials did not finish")
    let running = await MainActor.run { model.running }
    try check(running?.trials.allSatisfy { $0.status == .completed } == true, "Trials: \(running?.trials.map(\.status.label) ?? [])")
    await model.loadSelected(api: api)

    guard let input = await MainActor.run(body: { model.results?.inputs.first }) else {
        throw APIError(message: "experiments: no results")
    }
    let byVariant = { (id: String) in input.trials.first { $0.trial.variantId == id } }
    guard let astraTrial = byVariant(saves[0].variant.id), let solTrial = byVariant(saves[1].variant.id) else {
        throw APIError(message: "experiments: a Variant has no Trial")
    }
    try check(astraTrial.diff?.files.map(\.path) == ["README.md"], "astra diff \(astraTrial.diff?.files.map(\.path) ?? [])")
    try check(solTrial.diff?.files.map(\.path) == ["notes.md"], "sol diff \(solTrial.diff?.files.map(\.path) ?? [])")
    try check(solTrial.figures.toolCalls == 1, "sol figures \(solTrial.figures.toolCalls) tool calls")

    await MainActor.run {
        model.updateVerdict(input.id) { state in
            state.pickWinner(solTrial.trial)
            state.toggleRejected(astraTrial.trial.id)
            state.note = "Sol leaves the README alone"
        }
    }
    guard let verdict = await model.saveVerdict(input.id, api: api) else {
        throw APIError(message: "experiments: verdict failed: \(await MainActor.run { model.error ?? "" })")
    }
    try check(verdict.offer?.trialId == solTrial.id, "offer is for \(verdict.offer?.trialId ?? "nothing")")
    try check(verdict.verdict.rejectedTrialIds == [astraTrial.id], "rejected \(verdict.verdict.rejectedTrialIds)")
    let stored = await MainActor.run { model.results?.inputs.first?.verdict }
    try check(stored?.winnerVariantId == saves[1].variant.id, "results do not show the verdict")

    guard let report = await model.apply(trialID: solTrial.id, api: api) else {
        throw APIError(message: "experiments: apply failed: \(await MainActor.run { model.error ?? "" })")
    }
    let notes = try? String(contentsOf: folder.appendingPathComponent("notes.md"), encoding: .utf8)
    try check(report.applied == ["notes.md"] && report.conflicts.isEmpty, "apply report \(report)")
    try check(notes == "Sol notes\n", "notes.md is \(notes ?? "missing")")
    let readme = try String(contentsOf: folder.appendingPathComponent("README.md"), encoding: .utf8)
    try check(readme == "base\n", "the losing side touched README.md")
    print("smoke: experiments verdict recorded and winner applied (\(report.applied.joined(separator: ", ")))")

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

/// Each model's first turn calls `write` on its own file, then answers.
private func experimentReply(_ request: JSONValue) -> String {
    let model = request["model"]?.stringValue ?? ""
    let messages = request["messages"]?.arrayValue ?? []
    let hasTools = !(request["tools"]?.arrayValue ?? []).isEmpty
    let delta: String
    if hasTools, messages.last?["role"]?.stringValue == "user" {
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
