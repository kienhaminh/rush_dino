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

    public func retireSpec(projectID: String, slug: String) async throws {
        try await send("POST", Self.specsPath(projectID, "/\(Self.pathSegment(slug))/retire"))
    }

    public func reinstateSpec(projectID: String, slug: String) async throws {
        try await send("POST", Self.specsPath(projectID, "/\(Self.pathSegment(slug))/reinstate"))
    }
}

extension APIClient {
    public func getPins(projectID: String) async throws -> PinnedDocuments {
        try await get("/api/projects/\(Self.pathSegment(projectID))/pins")
    }

    public func pin(projectID: String, path: String) async throws {
        try await send("POST", "/api/projects/\(Self.pathSegment(projectID))/pins", body: .object(["path": .string(path)]))
    }

    public func unpin(projectID: String, path: String) async throws {
        try await send("DELETE", "/api/projects/\(Self.pathSegment(projectID))/pins", body: .object(["path": .string(path)]))
    }
}

extension APIClient {
    private static func uploadsPath(_ projectID: String) -> String {
        "/api/projects/\(pathSegment(projectID))/library/uploads"
    }

    public func getUploads(projectID: String) async throws -> [LibraryUpload] {
        try await get(Self.uploadsPath(projectID), as: LibraryUploadList.self).items
    }

    public func upload(projectID: String, path: String, text: String) async throws {
        try await send(
            "POST", Self.uploadsPath(projectID),
            body: .object(["path": .string(path), "text": .string(text)]),
            timeout: 120
        )
    }
}
