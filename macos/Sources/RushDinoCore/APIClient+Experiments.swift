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

    public func createExperiment(name: String, description: String = "") async throws -> Experiment {
        try await decode("POST", "/api/experiments", body: .object([
            "name": .string(name), "description": .string(description),
        ]))
    }

    public func getExperiment(_ id: String) async throws -> ExperimentView {
        try await get(Self.experimentPath(id))
    }

    public func archiveExperiment(_ id: String) async throws {
        try await send("POST", Self.experimentPath(id, "/archive"))
    }

    /// Replaces the draft's unused Variant, or adds a new one.
    public func saveVariant(experimentID: String, _ draft: VariantDraft) async throws -> VariantSaved {
        if let replacing = draft.replacing {
            return try await decode("PUT", Self.experimentPath(experimentID, "/variants/\(Self.pathSegment(replacing))"), body: draft.body)
        }
        return try await decode("POST", Self.experimentPath(experimentID, "/variants"), body: draft.body)
    }

    public func archiveVariant(experimentID: String, variantID: String) async throws {
        try await send("POST", Self.experimentPath(experimentID, "/variants/\(Self.pathSegment(variantID))/archive"))
    }

    /// Queues `input` against the Experiment's active Variants.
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

    public func saveVerdict(experimentID: String, inputID: String, _ state: VerdictState) async throws -> VerdictSaved {
        try await decode("PUT", Self.experimentPath(experimentID, "/inputs/\(Self.pathSegment(inputID))/verdict"), body: state.body)
    }

    public func judgeInput(experimentID: String, inputID: String) async throws -> Judgement {
        try await decode("POST", Self.experimentPath(experimentID, "/inputs/\(Self.pathSegment(inputID))/judgements"), body: .object([:]))
    }

    /// Applies the Trial's diff to its Project folder; conflicts are left untouched.
    public func applyTrial(experimentID: String, trialID: String) async throws -> ApplyReport {
        try await decode("POST", Self.experimentPath(experimentID, "/trials/\(Self.pathSegment(trialID))/apply"))
    }

    public func promoteVariant(experimentID: String, variantID: String) async throws -> Promotion {
        try await decode("POST", Self.experimentPath(experimentID, "/variants/\(Self.pathSegment(variantID))/promote"))
    }

    /// `approve`, `reject` or `revert`.
    public func decidePromotion(_ id: String, _ action: String) async throws -> Promotion {
        try await decode("POST", "/api/promotions/\(Self.pathSegment(id))/\(action)")
    }
}
