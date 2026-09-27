import Foundation

extension APIClient {
    private static func specsPath(_ projectID: String, _ rest: String = "") -> String {
        "/api/projects/\(pathSegment(projectID))/specs\(rest)"
    }

    public func getSpecs(projectID: String) async throws -> [SpecSummary] {
        try await get(Self.specsPath(projectID), as: SpecList.self).items
    }

    public func getSpec(projectID: String, slug: String) async throws -> SpecDetail {
        try await get(Self.specsPath(projectID, "/\(Self.pathSegment(slug))"))
    }

    public func decideSpec(
        projectID: String, slug: String, revisionID: String, decision: SpecDecision, note: String?
    ) async throws {
        var body: [String: JSONValue] = ["decision": .string(decision.rawValue)]
        if let note, !note.isEmpty { body["note"] = .string(note) }
        try await send(
            "POST",
            Self.specsPath(
                projectID,
                "/\(Self.pathSegment(slug))/revisions/\(Self.pathSegment(revisionID))/decision"
            ),
            body: .object(body)
        )
    }
}
