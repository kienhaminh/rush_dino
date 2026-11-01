import Foundation

extension APIClient {
    private static func experimentPath(_ id: String, _ rest: String = "") -> String {
        "/api/experiments/\(pathSegment(id))\(rest)"
    }

    private func decode<T: Decodable>(_ method: String, _ path: String, body: JSONValue? = nil) async throws -> T {
        let value = try await send(method, path, body: body)
        return try JSONDecoder().decode(T.self, from: JSONEncoder().encode(value))
    }

    public func getExperiments() async throws -> [Experiment] {
        try await get("/api/experiments", as: ExperimentList.self).items
    }

    public func createExperiment(_ draft: ExperimentDraft) async throws -> ExperimentView {
        try await decode("POST", "/api/experiments", body: draft.body)
    }

    public func getExperiment(_ id: String) async throws -> ExperimentView {
        try await get(Self.experimentPath(id))
    }

    /// Replaces the models later Trials run; finished Trials keep theirs.
    public func setExperimentModels(_ id: String, models: [ExperimentModel]) async throws -> ExperimentView {
        try await decode("PUT", Self.experimentPath(id, "/models"), body: .object([
            "models": .array(models.map(\.body)),
        ]))
    }

    public func archiveExperiment(_ id: String) async throws {
        try await send("POST", Self.experimentPath(id, "/archive"))
    }

    /// Queues `input` once per model and repeat.
    public func runTrials(
        experimentID: String, input: String, projectID: String?, repeats: Int?
    ) async throws -> TrialsResponse {
        var body: [String: JSONValue] = ["input": .string(input)]
        if let projectID { body["projectId"] = .string(projectID) }
        if let repeats { body["repeats"] = .number(Double(repeats)) }
        return try await decode("POST", Self.experimentPath(experimentID, "/trials"), body: .object(body))
    }

    public func getInputTrials(experimentID: String, inputID: String) async throws -> TrialsResponse {
        try await get(Self.experimentPath(experimentID, "/inputs/\(Self.pathSegment(inputID))"))
    }

    public func stopTrials(experimentID: String) async throws {
        try await send("POST", Self.experimentPath(experimentID, "/stop"))
    }

    public func getExperimentResults(_ id: String) async throws -> ExperimentResults {
        try await get(Self.experimentPath(id, "/results"))
    }

    /// Applies the Trial's diff to its Project folder; conflicts are left untouched.
    public func applyTrial(experimentID: String, trialID: String) async throws -> ApplyReport {
        try await decode("POST", Self.experimentPath(experimentID, "/trials/\(Self.pathSegment(trialID))/apply"))
    }
}
